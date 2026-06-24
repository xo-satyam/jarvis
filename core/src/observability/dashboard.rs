//! Localhost observability dashboard (Plan §13.4).
//!
//! A dependency-free HTTP server on 127.0.0.1 only (no auth, local access).
//! Serves a single HTML page plus a `/metrics` JSON endpoint. Starts lazily and
//! runs on its own thread. Chart rendering is done client-side from the JSON.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use super::Metrics;

/// Start the dashboard server on `127.0.0.1:port`, spawning a background
/// thread. Returns immediately. Bound to loopback only for privacy.
pub fn serve(port: u16) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    tracing::info!("dashboard listening on http://127.0.0.1:{port}");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if let Ok(s) = stream {
                let _ = handle(s);
            }
        }
    });
    Ok(())
}

fn handle(mut stream: TcpStream) -> std::io::Result<()> {
    let mut buf = [0u8; 1024];
    let n = stream.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req.split_whitespace().nth(1).unwrap_or("/");

    let (status, ctype, body) = if path.starts_with("/metrics") {
        ("200 OK", "application/json", Metrics::global().snapshot_json().to_string())
    } else if path == "/" || path.starts_with("/index") {
        ("200 OK", "text/html; charset=utf-8", INDEX_HTML.to_string())
    } else {
        ("404 Not Found", "text/plain", "not found".to_string())
    };

    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

/// The single-page dashboard. Polls /metrics every 2s and renders raw numbers
/// (text alternatives required by the accessibility spec) alongside bars.
const INDEX_HTML: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<title>JARVIS — Observability</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  :root { color-scheme: dark; }
  body { font: 14px -apple-system, system-ui, sans-serif; background:#0b0f14; color:#cdd9e5; margin:0; padding:24px; }
  h1 { font-size:18px; color:#39c5cf; }
  .grid { display:grid; grid-template-columns:repeat(auto-fit,minmax(260px,1fr)); gap:16px; }
  .card { background:#11161d; border:1px solid #1e2731; border-radius:10px; padding:16px; }
  .k { color:#7d8a99; } .v { font-size:22px; color:#fff; }
  table { width:100%; border-collapse:collapse; } td { padding:4px 0; border-bottom:1px solid #1e2731; }
  .warn { color:#ff6b6b; }
</style></head>
<body>
  <h1>J.A.R.V.I.S. — Local Observability</h1>
  <p class="k">127.0.0.1 only · no auth · updates every 2s</p>
  <div class="grid">
    <div class="card"><div class="k">Interactions</div><div class="v" id="interactions">—</div></div>
    <div class="card"><div class="k">Errors</div><div class="v" id="errors">—</div></div>
    <div class="card"><div class="k">Budget violations</div><div class="v warn" id="violations">—</div></div>
    <div class="card"><div class="k">Model state</div><div class="v" id="model">—</div></div>
  </div>
  <div class="card" style="margin-top:16px">
    <div class="k">Latency (p50 / p95, ms)</div>
    <table id="lat"><tbody></tbody></table>
  </div>
  <script>
  async function tick() {
    try {
      const r = await fetch('/metrics'); const m = await r.json();
      const c = m.counters || {};
      document.getElementById('interactions').textContent = c.interactions || 0;
      document.getElementById('errors').textContent = c.errors || 0;
      document.getElementById('violations').textContent = m.budget_violations || 0;
      document.getElementById('model').textContent = (m.gauges && m.gauges.model_loaded) ? 'loaded' : 'unloaded';
      const tb = document.querySelector('#lat tbody'); tb.innerHTML = '';
      for (const [stage, s] of Object.entries(m.latencies || {})) {
        const tr = document.createElement('tr');
        tr.innerHTML = `<td>${stage}</td><td>${s.p50} / ${s.p95}</td><td>${s.count}×</td>`;
        tb.appendChild(tr);
      }
    } catch (e) {}
  }
  tick(); setInterval(tick, 2000);
  </script>
</body></html>"#;

#[cfg(test)]
mod tests {
    #[test]
    fn html_has_metrics_poll() {
        assert!(super::INDEX_HTML.contains("/metrics"));
        assert!(super::INDEX_HTML.contains("JARVIS"));
    }
}
