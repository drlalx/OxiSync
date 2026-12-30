//! Minimal, panic-free Protobuf wire-format encoder and decoder used by BEP.
//!
//! Enforces strict bounds on varint length, message nesting depth, and field
//! skipping so malformed network frames cannot panic or exhaust memory.

use crate::ProtoError;

/// Maximum permitted nesting depth for embedded protobuf messages.
pub const MAX_NESTING_DEPTH: usize = 32;

const WIRE_VARINT: u8 = 0;
const WIRE_64BIT: u8 = 1;
const WIRE_LEN: u8 = 2;
const WIRE_32BIT: u8 = 5;

/// Protobuf wire encoder backed by a growable byte buffer.
#[derive(Debug, Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    /// Creates an empty encoder buffer.
    #[must_use]
    pub const fn new() -> Self {
        Self { buf: Vec::new() }
    }

    /// Consumes the encoder and returns the encoded bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Encodes a field tag (`(field_number << 3) | wire_type`).
    pub fn write_tag(&mut self, field_num: u32, wire_type: u8) {
        let key = (u64::from(field_num) << 3) | u64::from(wire_type);
        self.write_varint(key);
    }

    /// Encodes an unsigned base-128 varint.
    pub fn write_varint(&mut self, mut value: u64) {
        loop {
            let byte = (value & 0x7F) as u8;
            value >>= 7;
            if value == 0 {
                self.buf.push(byte);
                break;
            }
            self.buf.push(byte | 0x80);
        }
    }

    /// Encodes a `uint64` field if non-zero (proto3 default omission).
    pub fn write_u64(&mut self, field_num: u32, value: u64) {
        if value != 0 {
            self.write_tag(field_num, WIRE_VARINT);
            self.write_varint(value);
        }
    }

    /// Encodes an `int64` field if non-zero (two's complement 10-byte varint for negatives).
    pub fn write_i64(&mut self, field_num: u32, value: i64) {
        if value != 0 {
            self.write_tag(field_num, WIRE_VARINT);
            self.write_varint(value as u64);
        }
    }

    /// Encodes a `uint32` field if non-zero.
    pub fn write_u32(&mut self, field_num: u32, value: u32) {
        if value != 0 {
            self.write_tag(field_num, WIRE_VARINT);
            self.write_varint(u64::from(value));
        }
    }

    /// Encodes an `int32` field if non-zero (sign-extended to 64 bits per protobuf spec).
    pub fn write_i32(&mut self, field_num: u32, value: i32) {
        if value != 0 {
            self.write_tag(field_num, WIRE_VARINT);
            self.write_varint(i64::from(value) as u64);
        }
    }

    /// Encodes an `int32` value unconditionally (used inside packed repeated fields).
    pub fn write_raw_i32(&mut self, value: i32) {
        self.write_varint(i64::from(value) as u64);
    }

    /// Encodes a `bool` field if `true`.
    pub fn write_bool(&mut self, field_num: u32, value: bool) {
        if value {
            self.write_tag(field_num, WIRE_VARINT);
            self.write_varint(1);
        }
    }

    /// Encodes a `bytes` field if non-empty.
    pub fn write_bytes(&mut self, field_num: u32, data: &[u8]) {
        if !data.is_empty() {
            self.write_tag(field_num, WIRE_LEN);
            self.write_varint(data.len() as u64);
            self.buf.extend_from_slice(data);
        }
    }

    /// Encodes a `string` field if non-empty.
    pub fn write_string(&mut self, field_num: u32, value: &str) {
        if !value.is_empty() {
            self.write_bytes(field_num, value.as_bytes());
        }
    }

    /// Encodes an embedded message field unconditionally (preserving empty sub-messages).
    pub fn write_message(&mut self, field_num: u32, payload: &[u8]) {
        self.write_tag(field_num, WIRE_LEN);
        self.write_varint(payload.len() as u64);
        self.buf.extend_from_slice(payload);
    }
}

/// Protobuf wire decoder operating over a borrowed byte slice.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    rest: &'a [u8],
    depth: usize,
}

impl<'a> Reader<'a> {
    /// Creates a top-level reader over `input`.
    #[must_use]
    pub const fn new(input: &'a [u8]) -> Self {
        Self {
            rest: input,
            depth: 0,
        }
    }

    /// Creates a nested reader enforcing [`MAX_NESTING_DEPTH`].
    ///
    /// # Errors
    /// Returns [`ProtoError::NestingTooDeep`] if the nesting limit is exceeded.
    pub const fn nested(input: &'a [u8], parent_depth: usize) -> Result<Self, ProtoError> {
        let next = parent_depth + 1;
        if next > MAX_NESTING_DEPTH {
            return Err(ProtoError::NestingTooDeep);
        }
        Ok(Self {
            rest: input,
            depth: next,
        })
    }

    /// Current nesting depth.
    #[must_use]
    pub const fn depth(&self) -> usize {
        self.depth
    }

    /// Returns `true` when all input bytes have been consumed.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// Reads the next `(field_number, wire_type)` tag, or `Ok(None)` at end of input.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on truncated/malformed varint or invalid field number `0`.
    pub fn read_tag(&mut self) -> Result<Option<(u32, u8)>, ProtoError> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let key = self.read_varint()?;
        let wire_type = (key & 0x07) as u8;
        let field_num_u64 = key >> 3;
        if field_num_u64 == 0 {
            return Err(ProtoError::InvalidProtobuf("field number 0 is invalid"));
        }
        let field_num = u32::try_from(field_num_u64)
            .map_err(|_| ProtoError::InvalidProtobuf("field number overflow"))?;
        Ok(Some((field_num, wire_type)))
    }

    /// Reads an unsigned base-128 varint (at most 10 bytes).
    ///
    /// # Errors
    /// Returns [`ProtoError`] on unexpected EOF or varint overflow.
    pub fn read_varint(&mut self) -> Result<u64, ProtoError> {
        let mut value: u64 = 0;
        for shift_idx in 0u32..10 {
            let Some((&byte, tail)) = self.rest.split_first() else {
                return Err(ProtoError::InvalidProtobuf("truncated varint"));
            };
            self.rest = tail;
            let shift = shift_idx * 7;
            if shift_idx == 9 && byte > 1 {
                return Err(ProtoError::InvalidProtobuf("varint overflow"));
            }
            value |= u64::from(byte & 0x7F) << shift;
            if (byte & 0x80) == 0 {
                return Ok(value);
            }
        }
        Err(ProtoError::InvalidProtobuf("varint exceeded 10 bytes"))
    }

    /// Reads a length-delimited byte slice.
    ///
    /// # Errors
    /// Returns [`ProtoError`] if the wire type is wrong or input is truncated.
    pub fn read_bytes(&mut self, wire_type: u8) -> Result<&'a [u8], ProtoError> {
        if wire_type != WIRE_LEN {
            return Err(ProtoError::InvalidProtobuf(
                "expected length-delimited wire type",
            ));
        }
        let len_u64 = self.read_varint()?;
        let len = usize::try_from(len_u64)
            .map_err(|_| ProtoError::InvalidProtobuf("length exceeds usize"))?;
        let Some((slice, tail)) = self.rest.split_at_checked(len) else {
            return Err(ProtoError::InvalidProtobuf(
                "truncated length-delimited field",
            ));
        };
        self.rest = tail;
        Ok(slice)
    }

    /// Reads a length-delimited UTF-8 string.
    ///
    /// # Errors
    /// Returns [`ProtoError`] if the wire type is wrong, truncated, or invalid UTF-8.
    pub fn read_string(&mut self, wire_type: u8) -> Result<String, ProtoError> {
        let bytes = self.read_bytes(wire_type)?;
        let s = std::str::from_utf8(bytes)
            .map_err(|_| ProtoError::InvalidProtobuf("invalid UTF-8 string"))?;
        Ok(s.to_owned())
    }

    /// Ensures `wire_type` is varint and reads a `u64`.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on wire-type mismatch or malformed varint.
    pub fn read_u64(&mut self, wire_type: u8) -> Result<u64, ProtoError> {
        if wire_type != WIRE_VARINT {
            return Err(ProtoError::InvalidProtobuf("expected varint wire type"));
        }
        self.read_varint()
    }

    /// Reads an `i64` varint.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on wire-type mismatch or malformed varint.
    pub fn read_i64(&mut self, wire_type: u8) -> Result<i64, ProtoError> {
        Ok(self.read_u64(wire_type)? as i64)
    }

    /// Reads a `u32` varint.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on wire-type mismatch or malformed varint.
    pub fn read_u32(&mut self, wire_type: u8) -> Result<u32, ProtoError> {
        Ok(self.read_u64(wire_type)? as u32)
    }

    /// Reads an `i32` varint.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on wire-type mismatch or malformed varint.
    pub fn read_i32(&mut self, wire_type: u8) -> Result<i32, ProtoError> {
        Ok(self.read_u64(wire_type)? as i32)
    }

    /// Reads a `bool` varint.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on wire-type mismatch or malformed varint.
    pub fn read_bool(&mut self, wire_type: u8) -> Result<bool, ProtoError> {
        Ok(self.read_u64(wire_type)? != 0)
    }

    /// Skips an unknown field according to its wire type.
    ///
    /// # Errors
    /// Returns [`ProtoError`] on unsupported wire type or truncated data.
    pub fn skip_field(&mut self, wire_type: u8) -> Result<(), ProtoError> {
        match wire_type {
            WIRE_VARINT => {
                let _ = self.read_varint()?;
                Ok(())
            }
            WIRE_64BIT => {
                let Some((_, tail)) = self.rest.split_at_checked(8) else {
                    return Err(ProtoError::InvalidProtobuf("truncated 64-bit field"));
                };
                self.rest = tail;
                Ok(())
            }
            WIRE_LEN => {
                let _ = self.read_bytes(WIRE_LEN)?;
                Ok(())
            }
            WIRE_32BIT => {
                let Some((_, tail)) = self.rest.split_at_checked(4) else {
                    return Err(ProtoError::InvalidProtobuf("truncated 32-bit field"));
                };
                self.rest = tail;
                Ok(())
            }
            _ => Err(ProtoError::InvalidProtobuf("unsupported wire type")),
        }
    }
}
