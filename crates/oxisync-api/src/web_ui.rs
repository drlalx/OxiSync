//! Embedded Syncthing-layout-compatible Web UI (served on port 8384 when no
//! external `--gui-assets` Syncthing `gui/default/` directory is configured).

/// Self-contained two-column Syncthing-layout Web UI speaking `/rest/*`.
///
/// Layout mirrors Syncthing: Folders on the left, This Device & Remote Devices
/// on the right, plus interactive Add Folder/Device forms, Rescan, Pause/Resume,
/// Live Logs (SyncTrayzor-style), and Conflict resolution controls.
pub const EMBEDDED_INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>OxiSync — Syncthing-compatible Web UI</title>
<style>
  :root{--bg:#f4f6f8;--card:#fff;--border:#d8dee4;--accent:#0891b2;--text:#1f2937;--muted:#6b7280;--ok:#15803d;--warn:#b45309;--bad:#b91c1c}
  @media (prefers-color-scheme:dark){:root{--bg:#111827;--card:#1f2937;--border:#374151;--accent:#22d3ee;--text:#f3f4f6;--muted:#9ca3af;--ok:#4ade80;--warn:#fbbf24;--bad:#f87171}}
  *{box-sizing:border-box} body{margin:0;font:14px/1.45 system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--text)}
  header{background:var(--card);border-bottom:1px solid var(--border);padding:10px 20px;display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:8px}
  header h1{font-size:18px;margin:0;color:var(--accent)}
  nav button,.btn{margin-left:4px;padding:5px 10px;border:1px solid var(--border);background:var(--card);color:var(--text);border-radius:6px;cursor:pointer;font-size:13px}
  nav button.active{border-color:var(--accent);color:var(--accent);font-weight:600}
  main{max-width:1200px;margin:18px auto;padding:0 16px}
  .grid{display:grid;grid-template-columns:1fr 1fr;gap:16px}
  @media(max-width:800px){.grid{grid-template-columns:1fr}}
  .card{background:var(--card);border:1px solid var(--border);border-radius:8px;padding:14px;margin-bottom:14px}
  .card h2{font-size:15px;margin:0 0 10px;display:flex;justify-content:space-between;align-items:center}
  .mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;word-break:break-all}
  .muted{color:var(--muted)} .ok{color:var(--ok)} .warn{color:var(--warn)} .bad{color:var(--bad)}
  .badge{display:inline-block;padding:1px 7px;border-radius:999px;font-size:11px;border:1px solid var(--border)}
  .row{padding:8px 0;border-top:1px solid var(--border)}
  .form-row{display:flex;flex-wrap:wrap;gap:6px;margin-top:8px}
  .form-row input,.form-row select{padding:5px 8px;border:1px solid var(--border);border-radius:6px;background:var(--bg);color:var(--text);flex:1;min-width:120px}
  pre{max-height:420px;overflow:auto;background:var(--bg);padding:10px;border-radius:6px;border:1px solid var(--border)}
  .hidden{display:none}
</style>
</head>
<body>
<header>
  <h1>OxiSync <span class="muted" id="ver"></span> <span class="badge" id="global-state">starting</span></h1>
  <nav>
    <button class="btn" id="btn-pause" onclick="togglePause()">Pause All</button>
    <button class="btn" onclick="rescanAll()">Rescan All</button>
    <button id="tab-main" class="active" onclick="showTab('main')">Folders &amp; Devices</button>
    <button id="tab-logs" onclick="showTab('logs')">Live Logs</button>
    <button id="tab-conflicts" onclick="showTab('conflicts')">Conflicts</button>
  </nav>
</header>
<main>
  <section id="view-main" class="grid">
    <div>
      <div class="card">
        <h2>Folders <span class="muted" id="folder-count"></span></h2>
        <div id="folders">Loading…</div>
        <div class="row">
          <strong>Add Folder</strong>
          <div class="form-row">
            <input id="f-id" placeholder="Folder ID (e.g. docs)"/>
            <input id="f-path" placeholder="Path (e.g. /home/user/Sync)"/>
            <select id="f-type">
              <option value="sendreceive">Send &amp; Receive</option>
              <option value="sendonly">Send Only</option>
              <option value="receiveonly">Receive Only</option>
            </select>
            <button class="btn" onclick="addFolder()">Add</button>
          </div>
        </div>
      </div>
    </div>
    <div>
      <div class="card">
        <h2>This Device</h2>
        <div id="this-device" class="mono">Loading…</div>
      </div>
      <div class="card">
        <h2>Remote Devices <span class="muted" id="device-count"></span></h2>
        <div id="devices">Loading…</div>
        <div class="row">
          <strong>Add Device</strong>
          <div class="form-row">
            <input id="d-id" placeholder="Device ID (56 chars)"/>
            <input id="d-name" placeholder="Name"/>
            <input id="d-addr" placeholder="Address (dynamic or tcp://host:22000)" value="dynamic"/>
            <button class="btn" onclick="addDevice()">Add</button>
          </div>
        </div>
      </div>
    </div>
  </section>
  <section id="view-logs" class="hidden">
    <div class="card"><h2>Live Logs (SyncTrayzor Diagnostics)</h2><pre id="logs" class="mono">Enter API key if required.</pre></div>
  </section>
  <section id="view-conflicts" class="hidden">
    <div class="card"><h2>Detected Sync Conflicts</h2><div id="conflicts">None</div></div>
  </section>
</main>
<script>
const apiKey = new URLSearchParams(location.search).get('apikey') || localStorage.getItem('oxisync_apikey') || '';
if (apiKey) localStorage.setItem('oxisync_apikey', apiKey);
const headers = Object.assign({'Content-Type':'application/json'}, apiKey ? {'X-API-Key': apiKey} : {});
let pausedGlobal = false;
function esc(s){return String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));}
function showTab(t){
  for(const id of ['main','logs','conflicts']){
    document.getElementById('view-'+id).classList.toggle('hidden', id!==t);
    document.getElementById('tab-'+id).classList.toggle('active', id===t);
  }
}
async function togglePause(){
  await fetch(pausedGlobal?'/rest/system/resume':'/rest/system/pause',{method:'POST',headers});
  refresh();
}
async function rescanAll(){
  await fetch('/rest/db/scan',{method:'POST',headers});
  refresh();
}
async function rescanFolder(id){
  await fetch('/rest/db/scan?folder='+encodeURIComponent(id),{method:'POST',headers});
  refresh();
}
async function addFolder(){
  const id=document.getElementById('f-id').value.trim();
  const path=document.getElementById('f-path').value.trim();
  const type=document.getElementById('f-type').value;
  if(!id||!path)return;
  await fetch('/rest/config/folders/'+encodeURIComponent(id),{method:'PUT',headers,body:JSON.stringify({id,label:id,path,type})});
  document.getElementById('f-id').value='';
  document.getElementById('f-path').value='';
  refresh();
}
async function addDevice(){
  const deviceID=document.getElementById('d-id').value.trim();
  const name=document.getElementById('d-name').value.trim();
  const addr=document.getElementById('d-addr').value.trim()||'dynamic';
  if(!deviceID)return;
  await fetch('/rest/config/devices/'+encodeURIComponent(deviceID),{method:'PUT',headers,body:JSON.stringify({deviceID,name,addresses:[addr]})});
  document.getElementById('d-id').value='';
  document.getElementById('d-name').value='';
  refresh();
}
async function resolveConflict(folder,path,resolution){
  await fetch('/rest/oxisync/conflicts/resolve',{method:'POST',headers,body:JSON.stringify({folder,path,resolution})});
  refresh();
}
async function refresh(){
  try{
    const [status, ver, cfg, conns, logs, conf] = await Promise.all([
      fetch('/rest/system/status',{headers}).then(r=>r.json()),
      fetch('/rest/system/version',{headers}).then(r=>r.json()),
      fetch('/rest/config',{headers}).then(r=>r.json()),
      fetch('/rest/system/connections',{headers}).then(r=>r.json()),
      fetch('/rest/system/log',{headers}).then(r=>r.json()),
      fetch('/rest/oxisync/conflicts',{headers}).then(r=>r.json())
    ]);
    pausedGlobal = !!status.paused;
    document.getElementById('ver').textContent = ver.version || '';
    const gState = document.getElementById('global-state');
    gState.textContent = pausedGlobal ? 'paused' : 'running';
    gState.className = 'badge ' + (pausedGlobal ? 'warn' : 'ok');
    document.getElementById('btn-pause').textContent = pausedGlobal ? 'Resume All' : 'Pause All';
    document.getElementById('this-device').textContent = status.myID || '';

    const fs = cfg.folders || [];
    const fStats = await Promise.all(fs.map(f=>fetch('/rest/db/status?folder='+encodeURIComponent(f.id),{headers}).then(r=>r.json()).catch(()=>({}))));
    document.getElementById('folder-count').textContent = fs.length;
    document.getElementById('folders').innerHTML = fs.map((f,i)=>{
      const s=fStats[i]||{};
      const st=esc(s.state||'idle');
      return `<div class="row"><strong>${esc(f.label||f.id)}</strong> <span class="badge">${st}</span> <span class="muted mono">${esc(f.type)}</span> <button class="btn" onclick="rescanFolder('${esc(f.id)}')">Rescan</button><div class="muted mono">${esc(f.path)}</div><div class="muted mono">Local: ${s.localFiles||0} files (${s.localBytes||0} B) · Global: ${s.globalFiles||0} files</div></div>`;
    }).join('') || '<span class="muted">No folders configured.</span>';

    const ds = cfg.devices || [];
    const cmap = conns.connections || {};
    document.getElementById('device-count').textContent = ds.length;
    document.getElementById('devices').innerHTML = ds.map(d=>{
      const c=cmap[d.deviceID];
      const badge = d.paused ? '<span class="badge warn">paused</span>' : (c&&c.connected ? `<span class="badge ok">connected</span>` : '<span class="badge muted">disconnected</span>');
      return `<div class="row"><strong>${esc(d.name||d.deviceID.slice(0,7))}</strong> ${badge}<div class="muted mono">${esc(d.deviceID)}</div></div>`;
    }).join('') || '<span class="muted">No devices configured.</span>';

    document.getElementById('logs').textContent = (logs.messages||[]).map(m=>`${m.when} [${m.level}] ${m.message}`).join('\n') || 'No log messages yet.';
    const cs = conf.conflicts || [];
    document.getElementById('conflicts').innerHTML = cs.map(c=>`<div class="row mono warn">${esc(c.folder)}: ${esc(c.path)} <button class="btn" onclick="resolveConflict('${esc(c.folder)}','${esc(c.path)}','keep_original')">Keep Original</button> <button class="btn" onclick="resolveConflict('${esc(c.folder)}','${esc(c.path)}','keep_conflict')">Keep Conflict</button> <button class="btn" onclick="resolveConflict('${esc(c.folder)}','${esc(c.path)}','keep_both')">Keep Both</button></div>`).join('') || '<span class="ok">No conflicts detected.</span>';
  }catch(e){console.error(e);}
}
refresh(); setInterval(refresh, 4000);
</script>
</body>
</html>
"#;
