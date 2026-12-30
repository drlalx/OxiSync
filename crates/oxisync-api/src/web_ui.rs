//! Embedded Syncthing-layout-compatible Web UI (served on port 8384 when no
//! external `--gui-assets` Syncthing `gui/default/` directory is configured).

/// Minimal, self-contained two-column Syncthing-layout Web UI speaking `/rest/*`.
///
/// Layout mirrors Syncthing: Folders on the left, This Device & Remote Devices
/// on the right, plus tabs for Live Logs (SyncTrayzor-style) and Conflicts.
pub const EMBEDDED_INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>OxiSync — Syncthing-compatible Web UI</title>
<style>
  :root{--bg:#f4f6f8;--card:#fff;--border:#d8dee4;--accent:#0891b2;--text:#1f2937;--muted:#6b7280;--ok:#15803d;--warn:#b45309}
  @media (prefers-color-scheme:dark){:root{--bg:#111827;--card:#1f2937;--border:#374151;--accent:#22d3ee;--text:#f3f4f6;--muted:#9ca3af;--ok:#4ade80;--warn:#fbbf24}}
  *{box-sizing:border-box} body{margin:0;font:14px/1.45 system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--text)}
  header{background:var(--card);border-bottom:1px solid var(--border);padding:10px 20px;display:flex;justify-content:space-between;align-items:center}
  header h1{font-size:18px;margin:0;color:var(--accent)} nav button{margin-left:8px;padding:6px 12px;border:1px solid var(--border);background:var(--card);color:var(--text);border-radius:6px;cursor:pointer}
  nav button.active{border-color:var(--accent);color:var(--accent);font-weight:600}
  main{max-width:1200px;margin:18px auto;padding:0 16px}
  .grid{display:grid;grid-template-columns:1fr 1fr;gap:16px}
  @media(max-width:800px){.grid{grid-template-columns:1fr}}
  .card{background:var(--card);border:1px solid var(--border);border-radius:8px;padding:14px;margin-bottom:14px}
  .card h2{font-size:15px;margin:0 0 10px;display:flex;justify-content:space-between}
  .mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px}
  .muted{color:var(--muted)} .ok{color:var(--ok)} .warn{color:var(--warn)}
  pre{max-height:420px;overflow:auto;background:var(--bg);padding:10px;border-radius:6px;border:1px solid var(--border)}
  .hidden{display:none}
</style>
</head>
<body>
<header>
  <h1>OxiSync <span class="muted" id="ver"></span></h1>
  <nav>
    <button id="tab-main" class="active" onclick="showTab('main')">Folders &amp; Devices</button>
    <button id="tab-logs" onclick="showTab('logs')">Live Logs</button>
    <button id="tab-conflicts" onclick="showTab('conflicts')">Conflicts</button>
  </nav>
</header>
<main>
  <section id="view-main" class="grid">
    <div>
      <div class="card"><h2>Folders <span class="muted" id="folder-count"></span></h2><div id="folders">Loading…</div></div>
    </div>
    <div>
      <div class="card"><h2>This Device</h2><div id="this-device" class="mono">Loading…</div></div>
      <div class="card"><h2>Remote Devices <span class="muted" id="device-count"></span></h2><div id="devices">Loading…</div></div>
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
const headers = apiKey ? {'X-API-Key': apiKey} : {};
function showTab(t){
  for(const id of ['main','logs','conflicts']){
    document.getElementById('view-'+id).classList.toggle('hidden', id!==t);
    document.getElementById('tab-'+id).classList.toggle('active', id===t);
  }
}
async function refresh(){
  try{
    const [status, ver, cfg, logs, conf] = await Promise.all([
      fetch('/rest/system/status',{headers}).then(r=>r.json()),
      fetch('/rest/system/version',{headers}).then(r=>r.json()),
      fetch('/rest/config',{headers}).then(r=>r.json()),
      fetch('/rest/system/log',{headers}).then(r=>r.json()),
      fetch('/rest/oxisync/conflicts',{headers}).then(r=>r.json())
    ]);
    document.getElementById('ver').textContent = ver.version || '';
    document.getElementById('this-device').textContent = status.myID || '';
    const fs = cfg.folders || [];
    document.getElementById('folder-count').textContent = fs.length;
    document.getElementById('folders').innerHTML = fs.map(f=>`<div style="padding:6px 0;border-top:1px solid var(--border)"><strong>${f.label||f.id}</strong> <span class="muted mono">${f.type}</span><div class="muted mono">${f.path}</div></div>`).join('') || '<span class="muted">No folders configured.</span>';
    const ds = cfg.devices || [];
    document.getElementById('device-count').textContent = ds.length;
    document.getElementById('devices').innerHTML = ds.map(d=>`<div style="padding:6px 0;border-top:1px solid var(--border)"><strong>${d.name||d.deviceID.slice(0,7)}</strong><div class="muted mono">${d.deviceID}</div></div>`).join('') || '<span class="muted">No devices configured.</span>';
    document.getElementById('logs').textContent = (logs.messages||[]).map(m=>`${m.when} [${m.level}] ${m.message}`).join('\n') || 'No log messages yet.';
    const cs = conf.conflicts || [];
    document.getElementById('conflicts').innerHTML = cs.map(c=>`<div class="mono warn">${c.folder}: ${c.path}</div>`).join('') || '<span class="ok">No conflicts detected.</span>';
  }catch(e){console.error(e);}
}
refresh(); setInterval(refresh, 4000);
</script>
</body>
</html>
"#;
