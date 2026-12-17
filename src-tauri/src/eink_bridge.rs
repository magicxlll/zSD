use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use crate::host_sync::generate_pairing_token;

const MAX_RECEIPT_BODY_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EinkBridgeFramePayload {
    pub width: usize,
    pub height: usize,
    pub signature: String,
    pub pixels_b64: String,
    pub bw_b64: String,
    pub red_b64: String,
    pub use_flash_slot: bool,
    pub layout: String,
    pub target_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EinkBridgeReceipt {
    pub device_name: String,
    pub mac: Option<String>,
    pub fw: Option<String>,
    pub mtu: Option<u16>,
    pub batt_mv: Option<u16>,
    pub temp_c: Option<i16>,
    pub duration_ms: Option<u64>,
    pub push_performed: bool,
}

pub type FrameProvider = Arc<dyn Fn() -> Result<EinkBridgeFramePayload, String> + Send + Sync>;
pub type ReceiptHandler = Arc<dyn Fn(EinkBridgeReceipt) -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub struct EinkBridgeServer {
    pub port: u16,
    pub token: String,
}

impl EinkBridgeServer {
    pub fn start(frame_provider: FrameProvider, receipt_handler: ReceiptHandler) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("Không mở được cổng localhost Web Bluetooth Bridge: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Không đọc được cổng localhost Bridge: {e}"))?
            .port();
        let token = generate_pairing_token();
        let expected_token = token.clone();

        std::thread::spawn(move || {
            for stream_res in listener.incoming() {
                let Ok(stream) = stream_res else {
                    continue;
                };
                let fp = frame_provider.clone();
                let rh = receipt_handler.clone();
                let tok = expected_token.clone();
                std::thread::spawn(move || {
                    handle_bridge_client(stream, &tok, &fp, &rh);
                });
            }
        });

        Ok(Self { port, token })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/?token={}", self.port, self.token)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn extract_query_token(path_and_query: &str) -> Option<&str> {
    let (_, query) = path_and_query.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" {
                return Some(v.trim());
            }
        }
    }
    None
}

fn handle_bridge_client(
    mut stream: TcpStream,
    expected_token: &str,
    frame_provider: &FrameProvider,
    receipt_handler: &ReceiptHandler,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let mut reader = BufReader::new(&stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("");
    let route = raw_target.split('?').next().unwrap_or(raw_target);

    let mut header_token = String::new();
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("x-zsd-token") {
                        header_token = v.trim().to_string();
                    } else if k.trim().eq_ignore_ascii_case("content-length") {
                        if let Ok(len) = v.trim().parse::<usize>() {
                            content_length = len;
                        }
                    }
                }
            }
        }
    }

    let provided_tok = if route == "/" {
        extract_query_token(raw_target).unwrap_or(header_token.as_str())
    } else {
        header_token.as_str()
    };

    if expected_token.is_empty()
        || !constant_time_eq(expected_token.as_bytes(), provided_tok.as_bytes())
    {
        write_http_response(
            &mut stream,
            "401 Unauthorized",
            "application/json; charset=utf-8",
            br#"{"ok":false,"error":"Unauthorized bridge token"}"#,
        );
        return;
    }

    match (method, route) {
        ("GET", "/") => {
            let html = render_bridge_html(expected_token);
            write_http_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            );
        }
        ("GET", "/api/frame") => match frame_provider() {
            Ok(payload) => match serde_json::to_vec(&payload) {
                Ok(bytes) => write_http_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &bytes,
                ),
                Err(e) => write_http_response(
                    &mut stream,
                    "500 Internal Server Error",
                    "application/json; charset=utf-8",
                    format!("{{\"ok\":false,\"error\":{:?}}}", e.to_string()).as_bytes(),
                ),
            },
            Err(e) => write_http_response(
                &mut stream,
                "500 Internal Server Error",
                "application/json; charset=utf-8",
                format!("{{\"ok\":false,\"error\":{e:?}}}").as_bytes(),
            ),
        },
        ("POST", "/api/receipt") => {
            if content_length == 0 || content_length > MAX_RECEIPT_BODY_BYTES {
                write_http_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    br#"{"ok":false,"error":"Invalid receipt body size"}"#,
                );
                return;
            }
            let mut body = vec![0u8; content_length];
            if reader.read_exact(&mut body).is_err() {
                write_http_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    br#"{"ok":false,"error":"Incomplete request body"}"#,
                );
                return;
            }
            match serde_json::from_slice::<EinkBridgeReceipt>(&body) {
                Ok(receipt) => match receipt_handler(receipt) {
                    Ok(()) => write_http_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        br#"{"ok":true}"#,
                    ),
                    Err(e) => write_http_response(
                        &mut stream,
                        "500 Internal Server Error",
                        "application/json; charset=utf-8",
                        format!("{{\"ok\":false,\"error\":{e:?}}}").as_bytes(),
                    ),
                },
                Err(e) => write_http_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    format!("{{\"ok\":false,\"error\":{:?}}}", e.to_string()).as_bytes(),
                ),
            }
        }
        _ => {
            write_http_response(
                &mut stream,
                "404 Not Found",
                "application/json; charset=utf-8",
                br#"{"ok":false,"error":"Not found"}"#,
            );
        }
    }
}

fn render_bridge_html(token: &str) -> String {
    let token_json = serde_json::to_string(token).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"<!doctype html>
<html lang="vi">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>zSD — Cầu nối Web Bluetooth E-Ink (DIY-2_13C)</title>
<style>
  :root {{ color-scheme: dark; }}
  body {{
    margin: 0; padding: 24px;
    background: #111317; color: #e6e8ec;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    display: flex; justify-content: center;
  }}
  .card {{
    width: 100%; max-width: 640px;
    background: #181b21; border: 1px solid #2b303a; border-radius: 12px;
    padding: 20px; box-sizing: border-box;
  }}
  h1 {{ font-size: 18px; margin: 0 0 6px; }}
  .sub {{ font-size: 13px; color: #9ca3af; margin: 0 0 16px; line-height: 1.45; }}
  .preview-wrap {{
    display: flex; align-items: center; justify-content: center; gap: 20px;
    background: #111317; border: 1px solid #262b34; border-radius: 10px;
    padding: 16px; margin-bottom: 16px; flex-wrap: wrap;
  }}
  canvas {{
    border: 2px solid #353b47; border-radius: 4px;
    image-rendering: pixelated; background: #f6f4ec;
  }}
  .meta {{ font-size: 12px; color: #b7bec9; line-height: 1.65; min-width: 220px; }}
  .meta code {{ background: #222630; padding: 2px 6px; border-radius: 4px; }}
  .row {{ display: flex; flex-wrap: wrap; gap: 10px; margin-bottom: 12px; align-items: center; }}
  button {{
    background: #242934; color: #e6e8ec; border: 1px solid #373e4d;
    border-radius: 8px; padding: 9px 14px; font-size: 13px; font-weight: 600;
    cursor: pointer;
  }}
  button.primary {{ background: #2563eb; border-color: #3b82f6; color: #fff; }}
  button:disabled {{ opacity: 0.5; cursor: not-allowed; }}
  label.chk {{ display: flex; align-items: center; gap: 8px; font-size: 13px; color: #cbd5e1; cursor: pointer; }}
  .progress {{
    height: 8px; background: #232732; border-radius: 99px; overflow: hidden; margin-bottom: 12px;
  }}
  .progress > div {{
    height: 100%; width: 0%; background: #3b82f6; transition: width 0.12s linear;
  }}
  pre {{
    margin: 0; padding: 12px; border-radius: 8px;
    background: #0d0f13; border: 1px solid #242832;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 12px; line-height: 1.5; max-height: 220px; overflow: auto;
    white-space: pre-wrap; color: #cbd5e1;
  }}
</style>
</head>
<body>
<div class="card">
  <h1>zSD Web Bluetooth Bridge · DIY-2_13C</h1>
  <p class="sub">Dùng Chrome / Edge trên máy để quét &amp; đẩy trực tiếp ảnh 3 màu từ zSD sang màn E-Ink, đồng thời tự lưu địa chỉ MAC + FW + pin về ứng dụng zSD.</p>
  <div class="preview-wrap">
    <canvas id="cvs" width="120" height="252"></canvas>
    <div class="meta" id="meta">Đang tải khung ảnh từ zSD…</div>
  </div>
  <div class="row">
    <button id="btn-push" class="primary">Kết nối &amp; Đẩy ảnh lên E-Ink</button>
    <button id="btn-scan-save">Chỉ Quét &amp; Lưu MAC về zSD</button>
    <button id="btn-clock">Về lịch gốc (Mode 16)</button>
    <button id="btn-reload">Tải lại ảnh từ zSD</button>
  </div>
  <div class="row">
    <label class="chk"><input type="checkbox" id="chk-all" /> Hiện tất cả thiết bị BLE (nếu máy không hiện tên DIY-2_13C-xxxx)</label>
  </div>
  <div class="progress"><div id="bar"></div></div>
  <pre id="log"></pre>
</div>
<script>
const ZSD_TOKEN = {token_json};
const EPD_SERVICE = '62750001-d828-918d-fb46-b6c11c675aec';
const EPD_CHAR = '62750002-d828-918d-fb46-b6c11c675aec';
const EPD_VER = '62750003-d828-918d-fb46-b6c11c675aec';
const CMD_INIT = 0x01, CMD_REFRESH = 0x05, CMD_SET_TIME = 0x20, CMD_IMG_SLOT = 0x27, CMD_WRITE_IMG = 0x30;

let frameData = null;
const logEl = document.getElementById('log');
const barEl = document.getElementById('bar');
const metaEl = document.getElementById('meta');

function log(msg) {{
  const t = new Date().toLocaleTimeString('vi-VN', {{ hour12: false }});
  logEl.textContent += `[${{t}}] ${{msg}}\n`;
  logEl.scrollTop = logEl.scrollHeight;
}}

function b64ToBytes(b64) {{
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}}

function paintPreview(f) {{
  const cvs = document.getElementById('cvs');
  cvs.width = f.width;
  cvs.height = f.height;
  cvs.style.width = (f.width * (f.height > f.width ? 1.25 : 1.35)) + 'px';
  cvs.style.height = (f.height * (f.height > f.width ? 1.25 : 1.35)) + 'px';
  const ctx = cvs.getContext('2d');
  const px = b64ToBytes(f.pixelsB64);
  const img = ctx.createImageData(f.width, f.height);
  for (let i = 0; i < Math.min(px.length, f.width * f.height); i++) {{
    const c = px[i], o = i * 4;
    if (c === 1) {{ img.data[o]=21; img.data[o+1]=21; img.data[o+2]=21; }}
    else if (c === 2) {{ img.data[o]=200; img.data[o+1]=40; img.data[o+2]=32; }}
    else {{ img.data[o]=246; img.data[o+1]=244; img.data[o+2]=236; }}
    img.data[o+3] = 255;
  }}
  ctx.putImageData(img, 0, 0);
  metaEl.innerHTML =
    `Khổ ảnh: <code>${{f.width}}×${{f.height}}</code><br/>` +
    `Kiểu: <code>${{f.layout === 'landscape_dashboard' ? 'Ngang' : 'Dọc Lịch tháng'}}</code><br/>` +
    `Khe flash: <code>${{f.useFlashSlot ? 'Bật' : 'Tắt (RAM)'}}</code><br/>` +
    `Đích zSD: <code>${{f.targetName || 'Chưa chọn'}}</code>`;
}}

async function loadFrame() {{
  const res = await fetch('/api/frame', {{ headers: {{ 'X-ZSD-Token': ZSD_TOKEN }} }});
  if (!res.ok) throw new Error('Không tải được ảnh từ zSD (' + res.status + ')');
  frameData = await res.json();
  paintPreview(frameData);
  log('Đã nạp khung ảnh mới nhất từ zSD.');
}}

async function postReceipt(receipt) {{
  const res = await fetch('/api/receipt', {{
    method: 'POST',
    headers: {{ 'Content-Type': 'application/json', 'X-ZSD-Token': ZSD_TOKEN }},
    body: JSON.stringify(receipt),
  }});
  if (!res.ok) throw new Error('Không gửi được kết quả về zSD (' + res.status + ')');
}}

function setBusy(busy) {{
  for (const id of ['btn-push', 'btn-scan-save', 'btn-clock', 'btn-reload']) {{
    document.getElementById(id).disabled = busy;
  }}
}}

async function openEpdSession() {{
  if (!navigator.bluetooth) {{
    throw new Error('Trình duyệt này không hỗ trợ Web Bluetooth. Hãy mở link bằng Chrome hoặc Edge.');
  }}
  const showAll = document.getElementById('chk-all').checked;
  const reqOpts = showAll
    ? {{ acceptAllDevices: true, optionalServices: [EPD_SERVICE] }}
    : {{
        filters: [
          {{ namePrefix: 'DIY-2_13C-' }},
          {{ namePrefix: 'DIY-2_13' }},
          {{ namePrefix: 'DIY-' }},
          {{ namePrefix: 'NRF_EPD_' }},
          {{ namePrefix: 'DLG-CLOCK-' }},
        ],
        optionalServices: [EPD_SERVICE],
      }};
  const device = await navigator.bluetooth.requestDevice(reqOpts);
  log('Đang kết nối: ' + (device.name || device.id));
  const server = await device.gatt.connect();
  const service = await server.getPrimaryService(EPD_SERVICE);
  const chr = await service.getCharacteristic(EPD_CHAR);

  let verFw = null;
  try {{
    const vchr = await service.getCharacteristic(EPD_VER);
    const vbuf = await vchr.readValue();
    if (vbuf.byteLength > 0) verFw = '0x' + vbuf.getUint8(0).toString(16).padStart(2, '0');
  }} catch (_) {{}}

  const telemetry = {{ mtu: 0, fw: verFw, mac: null, battMv: null, tempC: null, imgRdy: 0 }};
  let onMtu = null, onImg = null;
  await chr.startNotifications();
  chr.addEventListener('characteristicvaluechanged', (ev) => {{
    const txt = new TextDecoder().decode(ev.target.value).trim();
    if (!txt || txt.includes('=')) log('<= ' + txt);
    if (txt.startsWith('mtu=')) {{
      const v = parseInt(txt.slice(4), 10);
      if (v > 0) {{ telemetry.mtu = v; if (onMtu) onMtu(v); }}
    }} else if (txt.startsWith('fw=')) {{
      telemetry.fw = txt.slice(3).trim();
    }} else if (txt.startsWith('mac=')) {{
      telemetry.mac = txt.slice(4).trim();
    }} else if (txt.startsWith('env=')) {{
      const parts = txt.slice(4).split(',');
      if (parts[0]) telemetry.tempC = parseInt(parts[0].trim(), 10);
      if (parts[1]) telemetry.battMv = parseInt(parts[1].trim(), 10);
    }} else if (txt === 'img=rdy') {{
      telemetry.imgRdy = 1; if (onImg) onImg(1);
    }} else if (txt.startsWith('img=err')) {{
      telemetry.imgRdy = -1; if (onImg) onImg(-1);
    }}
  }});

  const waitMtu = () => new Promise((resolve) => {{
    if (telemetry.mtu > 0) return resolve(telemetry.mtu);
    const t = setTimeout(() => resolve(telemetry.mtu || 20), 2000);
    onMtu = (v) => {{ clearTimeout(t); resolve(v); }};
  }});
  const waitImgRdy = () => new Promise((resolve, reject) => {{
    if (telemetry.imgRdy === 1) return resolve();
    if (telemetry.imgRdy === -1) return reject(new Error('Thiết bị báo img=err'));
    const t = setTimeout(() => reject(new Error('Timeout chờ img=rdy')), 8000);
    onImg = (st) => {{ clearTimeout(t); st === 1 ? resolve() : reject(new Error('Thiết bị báo img=err')); }};
  }});

  return {{ device, server, chr, telemetry, waitMtu, waitImgRdy }};
}}

async function writeWithFallback(chr, bytes, withResp) {{
  if (withResp && chr.writeValueWithResponse) return chr.writeValueWithResponse(bytes);
  if (!withResp && chr.writeValueWithoutResponse) return chr.writeValueWithoutResponse(bytes);
  return chr.writeValue(bytes);
}}

async function streamPlane(chr, plane, isBw, chunkSize, doneRef, totalBytes) {{
  let offset = 0, idx = 0, noReply = 0;
  while (offset < plane.length) {{
    const end = Math.min(offset + chunkSize, plane.length);
    const pkt = new Uint8Array(2 + (end - offset));
    pkt[0] = CMD_WRITE_IMG;
    pkt[1] = (isBw ? 0x0F : 0x00) | (offset === 0 ? 0x00 : 0xF0);
    pkt.set(plane.subarray(offset, end), 2);
    const useReply = idx < 8 || noReply === 0;
    try {{
      await writeWithFallback(chr, pkt, useReply);
    }} catch (_) {{
      await new Promise(r => setTimeout(r, 250));
      await writeWithFallback(chr, pkt, true);
    }}
    noReply = useReply ? 4 : Math.max(0, noReply - 1);
    doneRef.bytes += (end - offset);
    barEl.style.width = Math.min(100, Math.round((doneRef.bytes / totalBytes) * 100)) + '%';
    idx++;
    offset = end;
  }}
}}

document.getElementById('btn-reload').addEventListener('click', () => loadFrame().catch(e => log('Lỗi: ' + e.message)));

document.getElementById('btn-scan-save').addEventListener('click', async () => {{
  setBusy(true); barEl.style.width = '0%';
  let sess = null;
  try {{
    sess = await openEpdSession();
    await writeWithFallback(sess.chr, new Uint8Array([CMD_INIT]), true);
    await sess.waitMtu();
    await new Promise(r => setTimeout(r, 350));
    await postReceipt({{
      deviceName: sess.device.name || 'DIY-2_13C',
      mac: sess.telemetry.mac,
      fw: sess.telemetry.fw,
      mtu: sess.telemetry.mtu || null,
      battMv: sess.telemetry.battMv,
      tempC: sess.telemetry.tempC,
      durationMs: null,
      pushPerformed: false,
    }});
    log('Đã lưu thông số & MAC vào zSD thành công!');
  }} catch (e) {{
    log('Lỗi: ' + e.message);
  }} finally {{
    try {{ if (sess?.device?.gatt?.connected) sess.device.gatt.disconnect(); }} catch (_) {{}}
    setBusy(false);
  }}
}});

document.getElementById('btn-push').addEventListener('click', async () => {{
  setBusy(true); barEl.style.width = '0%';
  const t0 = performance.now();
  let sess = null;
  try {{
    await loadFrame();
    const bw = b64ToBytes(frameData.bwB64);
    const red = b64ToBytes(frameData.redB64);
    sess = await openEpdSession();
    await writeWithFallback(sess.chr, new Uint8Array([CMD_INIT]), true);
    const mtu = await sess.waitMtu();
    const chunkSize = Math.max(18, Math.min(240, (mtu || 20) - 2));
    log(`MTU=${{mtu}}, chunk=${{chunkSize}}B — đang truyền ảnh...`);

    if (frameData.useFlashSlot) {{
      sess.telemetry.imgRdy = 0;
      await writeWithFallback(sess.chr, new Uint8Array([CMD_IMG_SLOT, 0x01, 0x00]), true);
      await sess.waitImgRdy();
    }}
    const doneRef = {{ bytes: 0 }};
    const total = bw.length + red.length;
    await streamPlane(sess.chr, bw, true, chunkSize, doneRef, total);
    await streamPlane(sess.chr, red, false, chunkSize, doneRef, total);
    if (frameData.useFlashSlot) {{
      await writeWithFallback(sess.chr, new Uint8Array([CMD_IMG_SLOT, 0x02]), true);
    }}
    await writeWithFallback(sess.chr, new Uint8Array([CMD_REFRESH]), true);
    await new Promise(r => setTimeout(r, 300));
    const durMs = Math.round(performance.now() - t0);
    await postReceipt({{
      deviceName: sess.device.name || 'DIY-2_13C',
      mac: sess.telemetry.mac,
      fw: sess.telemetry.fw,
      mtu: mtu || null,
      battMv: sess.telemetry.battMv,
      tempC: sess.telemetry.tempC,
      durationMs: durMs,
      pushPerformed: true,
    }});
    log(`Hoàn tất đẩy ảnh trong ${{(durMs / 1000).toFixed(1)}}s và đã đồng bộ về zSD!`);
  }} catch (e) {{
    log('Lỗi: ' + e.message);
  }} finally {{
    try {{ if (sess?.device?.gatt?.connected) sess.device.gatt.disconnect(); }} catch (_) {{}}
    setBusy(false);
  }}
}});

document.getElementById('btn-clock').addEventListener('click', async () => {{
  setBusy(true);
  let sess = null;
  try {{
    if (!frameData) await loadFrame();
    sess = await openEpdSession();
    const ts = Math.floor(Date.now() / 1000) + 10;
    const tz = Math.round(-new Date().getTimezoneOffset() / 60);
    const mode = frameData.layout === 'landscape_dashboard' ? 1 : 16;
    const pkt = new Uint8Array([
      CMD_SET_TIME,
      (ts >>> 24) & 0xff, (ts >>> 16) & 0xff, (ts >>> 8) & 0xff, ts & 0xff,
      tz & 0xff, mode,
    ]);
    await writeWithFallback(sess.chr, pkt, true);
    await new Promise(r => setTimeout(r, 300));
    log(`Đã đồng bộ giờ & đưa màn về chế độ gốc (Mode ${{mode}}).`);
  }} catch (e) {{
    log('Lỗi: ' + e.message);
  }} finally {{
    try {{ if (sess?.device?.gatt?.connected) sess.device.gatt.disconnect(); }} catch (_) {{}}
    setBusy(false);
  }}
}});

loadFrame().catch(e => log('Lỗi tải khung ảnh: ' + e.message));
</script>
</body>
</html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn send_http(port: u16, req: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).to_string()
    }

    #[test]
    fn bridge_serves_html_frame_and_receipt_with_token_auth() {
        let received: Arc<Mutex<Option<EinkBridgeReceipt>>> = Arc::new(Mutex::new(None));
        let received_cb = received.clone();

        let fp: FrameProvider = Arc::new(|| {
            Ok(EinkBridgeFramePayload {
                width: 120,
                height: 252,
                signature: "sig-123".to_string(),
                pixels_b64: "AQID".to_string(),
                bw_b64: "AAAA".to_string(),
                red_b64: "////".to_string(),
                use_flash_slot: false,
                layout: "portrait_calendar".to_string(),
                target_name: "DIY-2_13C-2ABF".to_string(),
            })
        });
        let rh: ReceiptHandler = Arc::new(move |r| {
            *received_cb.lock().unwrap() = Some(r);
            Ok(())
        });

        let srv = EinkBridgeServer::start(fp, rh).unwrap();

        // 1. Unauthorized without token
        let r_unauth = send_http(srv.port, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r_unauth.starts_with("HTTP/1.1 401 Unauthorized"));

        // 2. HTML page with valid query token
        let r_html = send_http(
            srv.port,
            &format!("GET /?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", srv.token),
        );
        assert!(r_html.starts_with("HTTP/1.1 200 OK"));
        assert!(r_html.contains("62750001-d828-918d-fb46-b6c11c675aec"));
        assert!(r_html.contains("navigator.bluetooth.requestDevice"));

        // 3. GET /api/frame
        let r_frame = send_http(
            srv.port,
            &format!(
                "GET /api/frame HTTP/1.1\r\nHost: 127.0.0.1\r\nX-ZSD-Token: {}\r\n\r\n",
                srv.token
            ),
        );
        assert!(r_frame.starts_with("HTTP/1.1 200 OK"));
        assert!(r_frame.contains("sig-123"));

        // 4. POST /api/receipt
        let body = r#"{"deviceName":"DIY-2_13C-2ABF","mac":"18BC5A7C2ABF","fw":"v0.9","mtu":244,"battMv":3598,"tempC":26,"durationMs":1420,"pushPerformed":true}"#;
        let r_post = send_http(
            srv.port,
            &format!(
                "POST /api/receipt HTTP/1.1\r\nHost: 127.0.0.1\r\nX-ZSD-Token: {}\r\nContent-Length: {}\r\n\r\n{}",
                srv.token,
                body.len(),
                body
            ),
        );
        assert!(r_post.starts_with("HTTP/1.1 200 OK"));
        let got = received.lock().unwrap().clone().unwrap();
        assert_eq!(got.device_name, "DIY-2_13C-2ABF");
        assert_eq!(got.mac.as_deref(), Some("18BC5A7C2ABF"));
        assert_eq!(got.batt_mv, Some(3598));
        assert!(got.push_performed);
    }
}
