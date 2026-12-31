import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { spawn } from 'node:child_process';

const BIN = path.resolve('pc/target/debug/dualpad-pc');
const HTML_PATH = path.resolve('pc/web/settings.html');

async function waitForServer(port, timeoutMs = 4000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/api/info`);
      if (res.ok) return;
    } catch {}
    await new Promise(r => setTimeout(r, 80));
  }
  throw new Error('Server did not start in time');
}

test('settings.html avoids untrusted innerHTML and fixes key mapper & deadzone bugs', () => {
  const html = fs.readFileSync(HTML_PATH, 'utf8');
  assert.ok(!html.includes('.innerHTML'), 'settings.html must not assign innerHTML');
  assert.ok(html.includes('X-DualPad-Token'), 'must send CSRF token header');
  assert.ok(html.includes("image/svg+xml"), 'must validate QR content-type');
  assert.ok(html.includes("el('img'"), 'must render QR via <img> tag');
  assert.ok(html.includes('min: \'0\', max: \'45\''), 'deadzone slider must match server 0..45% range');
  assert.ok(html.includes('draggingDz'), 'must not overwrite slider while dragging');
  assert.ok(html.includes('xboxOpt.disabled = !vigemAvailable'), 'must disable Xbox when ViGEm unavailable');
  assert.ok(html.includes('ds4Opt.disabled = !vigemAvailable'), 'must disable DS4 when ViGEm unavailable');
  assert.ok(html.includes("if (e.code === 'Delete') return 'Delete';"), 'Delete key must be bindable');
  assert.ok(html.includes("'Unbind'"), 'must offer dedicated Unbind button');
  assert.ok(html.includes('{ keyMap: kmDraft }'), 'saving key map must preserve outputMode');
  assert.ok(!html.includes("outputMode: 'keyboard'"), 'must not force outputMode to keyboard on keymap save');
});

test('live admin server enforces CSRF, Host, Origin, validation, QR invite, and isolated APK share', async () => {
  assert.ok(fs.existsSync(BIN), `Binary not built at ${BIN}`);
  const cfgDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dualpad-dash-'));
  const apkPath = path.join(cfgDir, 'DualPad.apk');
  fs.writeFileSync(apkPath, Buffer.from('PK\x03\x04test-apk'));

  const httpPort = 13459;
  const udpPort = 13460;
  const apkPort = 13461;

  const proc = spawn(BIN, [], {
    env: {
      ...process.env,
      NO_WINDOW: '1',
      HTTP_PORT: String(httpPort),
      UDP_PORT: String(udpPort),
      APK_PORT: String(apkPort),
      DUALPAD_CONFIG_DIR: cfgDir,
      DUALPAD_APK_PATH: apkPath,
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });

  try {
    await waitForServer(httpPort);

    // 1. Fetch HTML and extract per-session admin token
    const htmlRes = await fetch(`http://127.0.0.1:${httpPort}/`);
    assert.equal(htmlRes.status, 200);
    assert.ok(htmlRes.headers.get('content-security-policy'));
    const html = await htmlRes.text();
    const match = html.match(/name="dualpad-token" content="([0-9a-f]{64})"/);
    assert.ok(match, 'HTML must contain injected 64-hex CSRF token');
    const token = match[1];

    // 2. Reject missing CSRF token
    const noTok = await fetch(`http://127.0.0.1:${httpPort}/api/pair/qr`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ prefSlot: 0 }),
    });
    assert.equal(noTok.status, 403);

    // 3. Reject cross-origin POST
    const badOrigin = await fetch(`http://127.0.0.1:${httpPort}/api/pair/qr`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        'X-DualPad-Token': token,
        'Origin': 'http://evil.example',
      },
      body: JSON.stringify({ prefSlot: 0 }),
    });
    assert.equal(badOrigin.status, 403);

    // 4. Create single-use QR invite and render SVG QR
    const qrInvRes = await fetch(`http://127.0.0.1:${httpPort}/api/pair/qr`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ prefSlot: 1 }),
    });
    assert.equal(qrInvRes.status, 200);
    const inv = await qrInvRes.json();
    assert.ok(inv.qrUri.startsWith('dualpad://'));

    const svgRes = await fetch(`http://127.0.0.1:${httpPort}/api/qr?text=${encodeURIComponent(inv.qrUri)}&size=215`);
    assert.equal(svgRes.status, 200);
    assert.ok(svgRes.headers.get('content-type').startsWith('image/svg+xml'));
    const svg = await svgRes.text();
    assert.ok(svg.includes('<svg'));

    // 5. Reject XSS payload in keyMap & invalid deadzone
    const xssRes = await fetch(`http://127.0.0.1:${httpPort}/api/players/1`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({
        keyMap: {
          up: 'W', down: 'S', left: 'A', right: 'D',
          a: '<img src=x onerror=alert(1)>', b: 'K', x: 'J', y: 'I',
          l1: 'Q', r1: 'E', l2: 'LShift', r2: 'L', l3: 'Z', r3: 'X',
          start: 'Enter', back: 'Tab',
        },
      }),
    });
    assert.equal(xssRes.status, 400);

    const badDz = await fetch(`http://127.0.0.1:${httpPort}/api/players/1`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ deadzone: 0.99 }),
    });
    assert.equal(badDz.status, 400);

    // 6. Valid deadzone persists in /api/info
    const okDz = await fetch(`http://127.0.0.1:${httpPort}/api/players/1`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ deadzone: 0.25 }),
    });
    assert.equal(okDz.status, 200);
    const info = await (await fetch(`http://127.0.0.1:${httpPort}/api/info`)).json();
    assert.equal(info.version, '1.2.0-beta.1');
    assert.equal(info.maxPlayers, 4);
    assert.equal(info.app, 'DualPad');
    assert.equal(info.vigemAvailable, false);
    assert.ok(Math.abs(info.players[0].settings.deadzone - 0.25) < 0.001);

    // 7. Isolated APK listener blocks admin routes & gates download
    const apkAdmin = await fetch(`http://127.0.0.1:${apkPort}/api/info`);
    assert.equal(apkAdmin.status, 404);
    const apkOff = await fetch(`http://127.0.0.1:${apkPort}/download/DualPad.apk`);
    assert.equal(apkOff.status, 403);

    const enableApk = await fetch(`http://127.0.0.1:${httpPort}/api/apk/share`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ enabled: true }),
    });
    assert.equal(enableApk.status, 200);
    const apkOn = await fetch(`http://127.0.0.1:${apkPort}/download/DualPad.apk`);
    assert.equal(apkOn.status, 200);
    const shaOn = await fetch(`http://127.0.0.1:${apkPort}/download/DualPad.apk.sha256`);
    assert.equal(shaOn.status, 200);
    assert.ok((await shaOn.text()).includes('DualPad.apk'));

    // 8. WebSocket connects and sends initial state snapshot
    const ws = new WebSocket(`ws://127.0.0.1:${httpPort}/ws`);
    const wsMsg = await new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error('WS timeout')), 2000);
      ws.onmessage = (ev) => {
        clearTimeout(t);
        resolve(JSON.parse(ev.data));
      };
      ws.onerror = reject;
    });
    ws.close();
    assert.equal(wsMsg.event, 'state');
    assert.equal(wsMsg.payload.version, '1.2.0-beta.1');
    assert.equal(wsMsg.payload.maxPlayers, 4);

    // 9. v1.2 endpoints: profiles, devices, driver consent gate, desktop, diagnostics
    const profRes = await (await fetch(`http://127.0.0.1:${httpPort}/api/profiles`)).json();
    assert.equal(profRes.profiles.length, 9);
    assert.equal(profRes.defaultProfile, 'default');
    // Virtual-controller profile MUST return 409 on Linux (no silent keyboard fallback)
    const applyPes = await fetch(`http://127.0.0.1:${httpPort}/api/profiles/apply`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ id: 'pes-compat' }),
    });
    assert.equal(applyPes.status, 409);
    const applyKb = await fetch(`http://127.0.0.1:${httpPort}/api/profiles/apply`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ id: 'keyboard-4p' }),
    });
    assert.equal(applyKb.status, 200);

    // Coexistence of "PES 2026" and "PES-2026" + rename + duplicate + import conflict policy
    const c1 = await (await fetch(`http://127.0.0.1:${httpPort}/api/profiles/save-as`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ name: 'PES 2026', description: 'space' }),
    })).json();
    const c2 = await (await fetch(`http://127.0.0.1:${httpPort}/api/profiles/save-as`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ name: 'PES-2026', description: 'hyphen' }),
    })).json();
    assert.notEqual(c1.profile.id, c2.profile.id);
    const impRej = await fetch(`http://127.0.0.1:${httpPort}/api/profiles/import`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ json: JSON.stringify(c1.profile), conflictPolicy: 'reject' }),
    });
    assert.equal(impRej.status, 409);
    const impKeep = await fetch(`http://127.0.0.1:${httpPort}/api/profiles/import`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ json: JSON.stringify(c1.profile), conflictPolicy: 'keepBoth' }),
    });
    assert.equal(impKeep.status, 200);
    assert.notEqual((await impKeep.json()).profile.id, c1.profile.id);

    // Production binary MUST NOT expose /api/test/telemetry
    const testRoute = await fetch(`http://127.0.0.1:${httpPort}/api/test/telemetry`);
    assert.equal(testRoute.status, 404);

    // Verify PRESET_MAPS[1..4] in settings.html have zero overlapping non-empty bindings
    const pmMatch = html.match(/const PRESET_MAPS = (\{[\s\S]*?\});/);
    assert.ok(pmMatch, 'PRESET_MAPS missing from settings.html');
    const pm = Function('"use strict"; return (' + pmMatch[1] + ');')();
    const seen = new Map();
    for (let slot = 1; slot <= 4; slot++) {
      for (const [k, v] of Object.entries(pm[slot])) {
        if (!v || v === 'Unbound') continue;
        assert.ok(!seen.has(v), `Duplicate preset key '${v}' between ${seen.get(v)} and P${slot}:${k}`);
        seen.set(v, `P${slot}:${k}`);
      }
    }

    const devRes = await (await fetch(`http://127.0.0.1:${httpPort}/api/devices/windows`)).json();
    assert.equal(devRes.supported, false);
    const drvSt = await (await fetch(`http://127.0.0.1:${httpPort}/api/driver/status`)).json();
    assert.equal(drvSt.status, 'unsupportedPlatform');
    const drvNoConsent = await fetch(`http://127.0.0.1:${httpPort}/api/driver/install`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ consent: false }),
    });
    assert.equal(drvNoConsent.status, 400);
    const deskRes = await (await fetch(`http://127.0.0.1:${httpPort}/api/desktop/settings`)).json();
    assert.equal(typeof deskRes.desktop.startWithWindows, 'boolean');
    const diagRes = await (await fetch(`http://127.0.0.1:${httpPort}/api/diagnostics`)).json();
    assert.equal(diagRes.version, '1.2.0-beta.1');
  } finally {
    proc.kill('SIGTERM');
    await new Promise(r => proc.once('exit', r));
    fs.rmSync(cfgDir, { recursive: true, force: true });
  }
});

test('extracted DualPad-v1.2.0-beta.1 layout discovers DualPad.apk without DUALPAD_APK_PATH and serves matching QR & SHA-256', async () => {
  assert.ok(fs.existsSync(BIN), `Binary not built at ${BIN}`);
  const { createHash } = await import('node:crypto');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dualpad-pkg-'));
  const pkgDir = path.join(root, 'DualPad-v1.2.0-beta.1');
  const winDir = path.join(pkgDir, 'windows');
  const androidDir = path.join(pkgDir, 'android');
  const cfgDir = path.join(root, 'cfg');
  fs.mkdirSync(winDir, { recursive: true });
  fs.mkdirSync(androidDir, { recursive: true });
  fs.mkdirSync(cfgDir, { recursive: true });

  const binCopy = path.join(winDir, 'dualpad-pc');
  fs.copyFileSync(BIN, binCopy);
  fs.chmodSync(binCopy, 0o755);

  const apkBytes = Buffer.from('PK\x03\x04dualpad-v1.2.0-testing-bundle-apk-bytes');
  const apkFile = path.join(androidDir, 'DualPad.apk');
  fs.writeFileSync(apkFile, apkBytes);
  const expectedSha = createHash('sha256').update(apkBytes).digest('hex');

  const httpPort = 13559;
  const udpPort = 13560;
  const apkPort = 13561;
  const env = { ...process.env };
  delete env.DUALPAD_APK_PATH;
  env.NO_WINDOW = '1';
  env.HTTP_PORT = String(httpPort);
  env.UDP_PORT = String(udpPort);
  env.APK_PORT = String(apkPort);
  env.DUALPAD_CONFIG_DIR = cfgDir;

  // Run from unrelated cwd (os.tmpdir()) to prove discovery relies on exe-relative layout, not cwd/env.
  const proc = spawn(binCopy, [], {
    cwd: os.tmpdir(),
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
  });

  try {
    await waitForServer(httpPort);
    const html = await (await fetch(`http://127.0.0.1:${httpPort}/`)).text();
    const token = html.match(/name="dualpad-token" content="([0-9a-f]{64})"/)[1];

    const info = await (await fetch(`http://127.0.0.1:${httpPort}/api/info`)).json();
    assert.equal(info.apkShare.apkAvailable, true, 'sibling ../android/DualPad.apk must be discovered automatically');
    assert.equal(info.apkShare.sha256, expectedSha);

    const enRes = await fetch(`http://127.0.0.1:${httpPort}/api/apk/share`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-DualPad-Token': token },
      body: JSON.stringify({ enabled: true }),
    });
    assert.equal(enRes.status, 200);
    const share = await enRes.json();
    assert.equal(share.enabled, true);
    assert.equal(share.sha256, expectedSha);

    const parsedUrl = new URL(share.apkUrl);
    assert.equal(parsedUrl.pathname, '/download/DualPad.apk');
    assert.equal(Number(parsedUrl.port), apkPort);

    const qrRes = await fetch(`http://127.0.0.1:${httpPort}/api/qr?text=${encodeURIComponent(share.apkUrl)}&size=215`);
    assert.equal(qrRes.status, 200);
    assert.ok(qrRes.headers.get('content-type').startsWith('image/svg+xml'));
    assert.ok((await qrRes.text()).includes('<svg'));

    const dlRes = await fetch(`http://127.0.0.1:${apkPort}${parsedUrl.pathname}`);
    assert.equal(dlRes.status, 200);
    const dlBuf = Buffer.from(await dlRes.arrayBuffer());
    assert.deepEqual(dlBuf, apkBytes);

    const shaText = (await (await fetch(`http://127.0.0.1:${apkPort}/download/DualPad.apk.sha256`)).text()).trim();
    assert.equal(shaText, `${expectedSha}  DualPad.apk`);
  } finally {
    proc.kill('SIGTERM');
    await new Promise(r => proc.once('exit', r));
    fs.rmSync(root, { recursive: true, force: true });
  }
});
