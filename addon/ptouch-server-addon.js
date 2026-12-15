(() => {
  const TOKEN_KEY = 'ptouch_server_api_token';
  const CSS_PX_PER_MM = 96 / 25.4;
  const ZOOM_STEPS = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0];

  const TAPE_PALETTE = [
    { name: 'White', hex: '#fafaf7' },
    { name: 'Matte White', hex: '#f3f3ef' },
    { name: 'Clear', hex: 'transparent' },
    { name: 'Matte Clear', hex: 'transparent' },
    { name: 'Black', hex: '#1d1d1d' },
    { name: 'Yellow', hex: '#f5d327' },
    { name: 'Red', hex: '#d8342c' },
    { name: 'Blue', hex: '#2160c4' },
    { name: 'Green', hex: '#2e9d4f' },
    { name: 'Matte Silver', hex: '#b9bdc3' },
    { name: 'Satin Gold', hex: '#c9a648' },
    { name: 'Satin Silver', hex: '#c4c7cc' },
    { name: 'Fluorescent Orange', hex: '#ff7a1a' },
    { name: 'Fluorescent Yellow', hex: '#e9f53b' },
    { name: 'Berry Pink', hex: '#d6478a' },
    { name: 'Light Gray', hex: '#cfd2d6' },
    { name: 'Lime Green', hex: '#9ccc3c' },
    { name: 'Pink', hex: '#f4a3c0' },
  ];

  const INK_PALETTE = [
    { name: 'Black', hex: '#111111' },
    { name: 'White', hex: '#ffffff' },
    { name: 'Red', hex: '#c62828' },
    { name: 'Blue', hex: '#1a4fa8' },
    { name: 'Gold', hex: '#b8902e' },
  ];

  const WIDTHS = [3.5, 6, 9, 12, 18, 24];

  // Install fetch wrapper immediately so Labeler's initial status call also carries Bearer token if set
  const origFetch = window.fetch.bind(window);
  window.fetch = async (input, init = {}) => {
    const url = typeof input === 'string' ? input : (input && input.url) || '';
    const isBackend = url.startsWith('api.php') || url.includes('/api.php') || url.startsWith('/api/ptouch-server');
    const token = sessionStorage.getItem(TOKEN_KEY) || '';
    const nextInit = { ...init };
    if (isBackend && token) {
      const headers = new Headers(init.headers || (input instanceof Request ? input.headers : undefined));
      if (!headers.has('Authorization')) {
        headers.set('Authorization', `Bearer ${token}`);
      }
      nextInit.headers = headers;
    }
    const res = await origFetch(input, nextInit);
    if (isBackend && res.status === 401) {
      window.dispatchEvent(new CustomEvent('ptouch-server:auth-required'));
    }
    return res;
  };

  let state = {
    tape: null,
    hardware: null,
    presets: [],
    requireWebApproval: false,
    jobs: [],
    activeTab: 'tape',
    authNeeded: false,
  };

  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

  async function api(path, opts = {}) {
    const res = await fetch(path, { cache: 'no-store', ...opts });
    let data = {};
    try {
      data = await res.json();
    } catch {
      data = {};
    }
    return { ok: res.ok, status: res.status, data };
  }

  function swatchStyle(bgColor, fgColor) {
    if (!bgColor || bgColor === 'transparent') {
      return `color:${esc(fgColor || '#111111')}`;
    }
    return `background:${esc(bgColor)};color:${esc(fgColor || '#111111')}`;
  }

  function swatchClass(bgColor, bgName) {
    const clear = bgColor === 'transparent' || (bgName || '').toLowerCase().includes('clear');
    return `pm-swatch${clear ? ' pm-clear' : ''}`;
  }

  function buildUi() {
    const main = document.querySelector('main');
    if (!main || document.getElementById('ptouch-server-bar')) return;

    const bar = document.createElement('section');
    bar.id = 'ptouch-server-bar';
    bar.className = 'pm-bar';
    bar.setAttribute('aria-label', 'PT-2430PC Tape & Agent Queue');
    bar.innerHTML = `
      <div class="pm-bar-group">
        <span class="pm-pill" id="pm-hw-pill">Hardware: checking…</span>
        <span class="pm-pill" id="pm-tape-pill">
          <span class="pm-swatch" id="pm-tape-swatch">Aa</span>
          <span id="pm-tape-label">Loading tape…</span>
        </span>
        <span class="pm-pill pm-warn" id="pm-mismatch-pill" hidden></span>
        <button type="button" class="pm-btn" id="pm-open-tape">Tape Cassette…</button>
      </div>
      <div class="pm-bar-group">
        <button type="button" class="pm-btn" id="pm-open-token" hidden>Set API Token…</button>
        <button type="button" class="pm-btn" id="pm-open-jobs">
          Agent Queue <span class="pm-badge" id="pm-jobs-badge">0</span>
        </button>
      </div>
    `;
    main.parentNode.insertBefore(bar, main);

    const dialog = document.createElement('dialog');
    dialog.id = 'pm-dialog';
    dialog.className = 'pm-dialog';
    dialog.innerHTML = `
      <div class="pm-dialog-head">
        <div class="pm-tabs">
          <button type="button" class="pm-tab active" data-tab="tape">Tape Cassette</button>
          <button type="button" class="pm-tab" data-tab="jobs">Agent Queue &amp; MCP <span class="pm-badge" id="pm-jobs-tab-badge">0</span></button>
        </div>
        <button type="button" class="pm-btn" id="pm-close">Close</button>
      </div>
      <div class="pm-dialog-body">
        <div id="pm-panel-tape">
          <p class="pm-note" id="pm-tape-note">
            The Brother PT-2430PC detects cassette <strong>width</strong> via mechanical sensors, but does not sense tape or ink <strong>colors</strong>. Choose your loaded cassette below so previews stay accurate across sessions.
          </p>
          <div id="pm-presets" class="pm-presets" style="margin-top:12px"></div>
          <form id="pm-tape-form" style="margin-top:14px;display:grid;gap:12px">
            <div class="pm-grid">
              <label class="pm-field">
                Tape Width (mm)
                <select id="pm-width">${WIDTHS.map((w) => `<option value="${w}">${w} mm</option>`).join('')}</select>
              </label>
              <label class="pm-field">
                Background Color
                <select id="pm-bg">${TAPE_PALETTE.map((c) => `<option value="${esc(c.name)}">${esc(c.name)}</option>`).join('')}</select>
              </label>
              <label class="pm-field">
                Text / Ink Color
                <select id="pm-fg">${INK_PALETTE.map((c) => `<option value="${esc(c.name)}">${esc(c.name)}</option>`).join('')}</select>
              </label>
              <label class="pm-field">
                Label / Notes
                <input id="pm-name" type="text" maxlength="60" placeholder="e.g. Black on White">
              </label>
              <label class="pm-field">
                Cassette SKU (optional)
                <input id="pm-sku" type="text" maxlength="32" placeholder="e.g. TZe-231">
              </label>
            </div>
            <label style="display:flex;align-items:center;gap:8px;font-size:13px">
              <input id="pm-use-hw-width" type="checkbox" checked>
              Use live printer-detected width when connected (recommended)
            </label>
            <div style="display:flex;flex-wrap:wrap;gap:8px;justify-content:flex-end">
              <button type="button" class="pm-btn" id="pm-save-preset">Apply &amp; Save Preset</button>
              <button type="submit" class="pm-btn pm-primary">Apply Loaded Tape</button>
            </div>
          </form>
        </div>
        <div id="pm-panel-jobs" hidden>
          <div class="pm-switch-row">
            <div>
              <strong>Require Web UI click to approve agent prints</strong>
              <div style="font-size:12px;color:var(--muted)">When ON, MCP <code>print_label</code> will direct you here instead of printing directly.</div>
            </div>
            <input id="pm-require-approval" type="checkbox">
          </div>
          <div class="pm-mcp-box" style="margin-top:10px">
            <div><strong>MCP Streamable HTTP:</strong> <code id="pm-mcp-url"></code></div>
            <button type="button" class="pm-btn" id="pm-copy-mcp">Copy URL</button>
          </div>
          <div id="pm-jobs-list" class="pm-job-list" style="margin-top:12px"></div>
        </div>
      </div>
    `;
    document.body.appendChild(dialog);

    document.getElementById('pm-open-tape').addEventListener('click', () => openDialog('tape'));
    document.getElementById('pm-open-jobs').addEventListener('click', () => openDialog('jobs'));
    document.getElementById('pm-close').addEventListener('click', () => dialog.close());
    document.getElementById('pm-open-token').addEventListener('click', promptToken);

    dialog.querySelectorAll('.pm-tab').forEach((btn) => {
      btn.addEventListener('click', () => setTab(btn.dataset.tab));
    });

    document.getElementById('pm-tape-form').addEventListener('submit', (e) => {
      e.preventDefault();
      saveLoadedTape(false);
    });
    document.getElementById('pm-save-preset').addEventListener('click', () => saveLoadedTape(true));

    document.getElementById('pm-require-approval').addEventListener('change', async (e) => {
      const res = await api('/api/ptouch-server/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ require_web_approval: e.target.checked }),
      });
      if (res.ok) {
        state.requireWebApproval = Boolean(res.data.require_web_approval);
      }
    });

    document.getElementById('pm-copy-mcp').addEventListener('click', async () => {
      const url = `${window.location.origin}/mcp`;
      try {
        await navigator.clipboard.writeText(url);
        document.getElementById('pm-copy-mcp').textContent = 'Copied!';
        setTimeout(() => { document.getElementById('pm-copy-mcp').textContent = 'Copy URL'; }, 1500);
      } catch {}
    });

    window.addEventListener('ptouch-server:auth-required', () => {
      state.authNeeded = true;
      const btn = document.getElementById('pm-open-token');
      if (btn) btn.hidden = false;
    });
  }

  function promptToken() {
    const cur = sessionStorage.getItem(TOKEN_KEY) || '';
    const next = window.prompt('Enter ptouch-server API Bearer token:', cur);
    if (next !== null) {
      if (next.trim()) sessionStorage.setItem(TOKEN_KEY, next.trim());
      else sessionStorage.removeItem(TOKEN_KEY);
      refreshAll(true);
    }
  }

  function setTab(tab) {
    state.activeTab = tab;
    const dialog = document.getElementById('pm-dialog');
    dialog.querySelectorAll('.pm-tab').forEach((t) => t.classList.toggle('active', t.dataset.tab === tab));
    document.getElementById('pm-panel-tape').hidden = tab !== 'tape';
    document.getElementById('pm-panel-jobs').hidden = tab !== 'jobs';
  }

  function openDialog(tab) {
    setTab(tab);
    syncForm();
    renderPresets();
    renderJobs();
    const dialog = document.getElementById('pm-dialog');
    if (!dialog.open) dialog.showModal();
  }

  function findColorHex(palette, name, fallback) {
    const found = palette.find((c) => c.name.toLowerCase() === (name || '').toLowerCase());
    return found ? found.hex : fallback;
  }

  function syncForm() {
    const t = state.tape;
    if (!t) return;
    document.getElementById('pm-width').value = String(t.width_mm);
    document.getElementById('pm-bg').value = t.bg_name || 'White';
    document.getElementById('pm-fg').value = t.fg_name || 'Black';
    document.getElementById('pm-name').value = t.name || '';
    document.getElementById('pm-sku').value = t.sku || '';
    document.getElementById('pm-use-hw-width').checked = Boolean(t.use_hardware_width);
    document.getElementById('pm-require-approval').checked = Boolean(state.requireWebApproval);
    document.getElementById('pm-mcp-url').textContent = `${window.location.origin}/mcp`;
  }

  function renderBar() {
    const hwPill = document.getElementById('pm-hw-pill');
    const tapeSwatch = document.getElementById('pm-tape-swatch');
    const tapeLabel = document.getElementById('pm-tape-label');
    const mismatchPill = document.getElementById('pm-mismatch-pill');
    const badge = document.getElementById('pm-jobs-badge');
    const tabBadge = document.getElementById('pm-jobs-tab-badge');
    if (!hwPill) return;

    const hw = state.hardware;
    if (hw) {
      if (hw.mock) {
        hwPill.textContent = `Mock PT-2430PC · ${hw.hardware_width_mm || '?'} mm`;
      } else if (hw.connected) {
        hwPill.textContent = `${hw.model || 'PT-2430PC'} · HW: ${hw.hardware_width_mm ? `${hw.hardware_width_mm} mm` : 'no tape'}`;
      } else {
        hwPill.textContent = 'Printer disconnected';
      }
    }

    const t = state.tape;
    if (t) {
      tapeSwatch.className = swatchClass(t.bg_color, t.bg_name);
      tapeSwatch.setAttribute('style', swatchStyle(t.bg_color, t.fg_color));
      const sku = t.sku ? ` (${t.sku})` : '';
      tapeLabel.textContent = `${t.effective_width_mm ?? t.width_mm} mm · ${t.fg_name} on ${t.bg_name}${sku}`;
    }

    if (hw && hw.width_mismatch) {
      mismatchPill.hidden = false;
      mismatchPill.textContent = `Cassette changed to ${hw.hardware_width_mm} mm — confirm colors`;
    } else {
      mismatchPill.hidden = true;
    }

    const pendingCount = (state.jobs || []).filter((j) => j.status === 'pending').length;
    badge.textContent = String(pendingCount);
    badge.className = `pm-badge${pendingCount > 0 ? ' has-pending' : ''}`;
    tabBadge.textContent = String(pendingCount);
    tabBadge.className = `pm-badge${pendingCount > 0 ? ' has-pending' : ''}`;
  }

  function renderPresets() {
    const box = document.getElementById('pm-presets');
    if (!box) return;
    const cur = state.tape;
    box.innerHTML = (state.presets || []).map((p) => {
      const active = cur && Number(cur.width_mm) === Number(p.width_mm) && cur.bg_name === p.bg_name && cur.fg_name === p.fg_name;
      return `
        <div class="pm-preset-card${active ? ' active' : ''}" data-preset-id="${esc(p.id)}">
          <button type="button" class="pm-preset-del" data-del-preset="${esc(p.id)}" title="Remove preset" aria-label="Remove preset">×</button>
          <div style="display:flex;align-items:center;gap:8px">
            <span class="${swatchClass(p.bg_color, p.bg_name)}" style="${swatchStyle(p.bg_color, p.fg_color)}">Aa</span>
            <strong>${esc(p.width_mm)} mm</strong>
            ${p.sku ? `<span style="font-size:11px;color:var(--muted)">${esc(p.sku)}</span>` : ''}
          </div>
          <div style="font-size:12px">${esc(p.name)}</div>
        </div>
      `;
    }).join('');

    box.querySelectorAll('.pm-preset-card').forEach((card) => {
      card.addEventListener('click', async (e) => {
        if (e.target.closest('[data-del-preset]')) return;
        const p = (state.presets || []).find((x) => x.id === card.dataset.presetId);
        if (!p) return;
        await applyTapePayload({
          width_mm: p.width_mm,
          use_hardware_width: document.getElementById('pm-use-hw-width').checked,
          bg_color: p.bg_color,
          bg_name: p.bg_name,
          fg_color: p.fg_color,
          fg_name: p.fg_name,
          media_type: p.media_type || 'Laminated tape',
          sku: p.sku || null,
          name: p.name,
          save_as_preset: false,
        });
      });
    });

    box.querySelectorAll('[data-del-preset]').forEach((btn) => {
      btn.addEventListener('click', async (e) => {
        e.stopPropagation();
        const id = btn.dataset.delPreset;
        const res = await api(`/api/ptouch-server/presets/${encodeURIComponent(id)}`, { method: 'DELETE' });
        if (res.ok) {
          state.presets = res.data.presets || [];
          renderPresets();
        }
      });
    });
  }

  function renderJobs() {
    const box = document.getElementById('pm-jobs-list');
    if (!box) return;
    if (!state.jobs || !state.jobs.length) {
      box.innerHTML = '<p class="pm-note">No agent-staged labels yet. Ask an MCP-connected agent to preview a label.</p>';
      return;
    }
    box.innerHTML = state.jobs.map((j) => `
      <div class="pm-job">
        <div class="pm-job-meta">
          <div>
            <strong>${esc(j.description || 'Agent Label')}</strong>
            <span style="color:var(--muted)"> · ${esc(j.width_mm)} × ${esc(j.length_mm)} mm · ${esc(j.copies)} copy/copies</span>
          </div>
          <span class="pm-status-tag ${esc(j.status)}">${esc(j.status)}</span>
        </div>
        <div class="pm-job-preview">
          <img data-job-preview="${esc(j.id)}" src="/api/ptouch-server/jobs/${encodeURIComponent(j.id)}/preview.png?t=${encodeURIComponent(j.created_at)}" alt="Preview for ${esc(j.id)}">
        </div>
        <div class="pm-job-meta">
          <span style="color:var(--muted);font-size:12px">ID: <code>${esc(j.id)}</code> · ${esc(new Date(j.created_at).toLocaleString())}</span>
          ${j.status === 'pending' ? `
            <div style="display:flex;gap:8px">
              <button type="button" class="pm-btn pm-danger" data-reject="${esc(j.id)}">Cancel</button>
              <button type="button" class="pm-btn pm-primary" data-approve="${esc(j.id)}">Approve &amp; Print</button>
            </div>
          ` : ''}
        </div>
      </div>
    `).join('');

    box.querySelectorAll('[data-approve]').forEach((btn) => {
      btn.addEventListener('click', async () => {
        btn.disabled = true;
        btn.textContent = 'Printing…';
        const res = await api(`/api/ptouch-server/jobs/${encodeURIComponent(btn.dataset.approve)}/approve`, { method: 'POST' });
        await refreshJobs();
        if (!res.ok) {
          alert(res.data.error || 'Printing failed');
        }
        const retryBtn = document.getElementById('retry');
        if (retryBtn) retryBtn.click();
      });
    });

    box.querySelectorAll('[data-reject]').forEach((btn) => {
      btn.addEventListener('click', async () => {
        btn.disabled = true;
        await api(`/api/ptouch-server/jobs/${encodeURIComponent(btn.dataset.reject)}/reject`, { method: 'POST' });
        await refreshJobs();
      });
    });

    const token = sessionStorage.getItem(TOKEN_KEY);
    if (token) {
      box.querySelectorAll('img[data-job-preview]').forEach(async (img) => {
        try {
          const res = await fetch(img.getAttribute('src'));
          if (res.ok) {
            const blob = await res.blob();
            img.src = URL.createObjectURL(blob);
          }
        } catch {}
      });
    }
  }

  async function saveLoadedTape(savePreset) {
    const bgName = document.getElementById('pm-bg').value;
    const fgName = document.getElementById('pm-fg').value;
    const widthMm = Number(document.getElementById('pm-width').value);
    const sku = document.getElementById('pm-sku').value.trim() || null;
    const rawName = document.getElementById('pm-name').value.trim();
    const name = rawName || `${fgName} on ${bgName}`;
    await applyTapePayload({
      width_mm: widthMm,
      use_hardware_width: document.getElementById('pm-use-hw-width').checked,
      bg_color: findColorHex(TAPE_PALETTE, bgName, '#fafaf7'),
      bg_name: bgName,
      fg_color: findColorHex(INK_PALETTE, fgName, '#111111'),
      fg_name: fgName,
      media_type: 'Laminated tape',
      sku,
      name,
      save_as_preset: savePreset,
    });
  }

  async function applyTapePayload(payload) {
    const res = await api('/api/ptouch-server/tape', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    if (!res.ok) {
      alert(res.data.error || 'Could not update tape profile');
      return;
    }
    state.tape = res.data.tape;
    state.hardware = res.data.hardware;
    if (res.data.presets) state.presets = res.data.presets;
    syncForm();
    renderPresets();
    renderBar();
    // Refresh Labeler's own printer status so its canvas preview picks up the new colors/width immediately
    const retryBtn = document.getElementById('retry');
    if (retryBtn) retryBtn.click();
  }

  async function refreshTape() {
    const res = await api('/api/ptouch-server/tape');
    if (!res.ok) return;
    state.tape = res.data.tape;
    state.hardware = res.data.hardware;
    state.presets = res.data.presets || [];
    state.requireWebApproval = Boolean(res.data.require_web_approval);
    renderBar();
    const dialog = document.getElementById('pm-dialog');
    if (dialog && dialog.open && state.activeTab === 'tape') {
      syncForm();
      renderPresets();
    }
  }

  async function refreshJobs() {
    const res = await api('/api/ptouch-server/jobs');
    if (!res.ok) return;
    state.jobs = res.data.jobs || [];
    if (typeof res.data.require_web_approval === 'boolean') {
      state.requireWebApproval = res.data.require_web_approval;
    }
    renderBar();
    const dialog = document.getElementById('pm-dialog');
    if (dialog && dialog.open && state.activeTab === 'jobs') {
      syncForm();
      renderJobs();
    }
  }

  async function refreshAll(includeLabeler = false) {
    await Promise.all([refreshTape(), refreshJobs()]);
    if (includeLabeler) {
      const retryBtn = document.getElementById('retry');
      if (retryBtn) retryBtn.click();
    }
  }

  /* ---------- Preview zoom & side ruler ---------- */

  const zoomState = {
    mode: 'fit',
    zoom: 1.0,
    effectiveZoom: 1.0,
    rafPending: false,
  };

  function readLabelMetrics(preview) {
    const tapeInfoText = (document.getElementById('tape-info')?.textContent || '').trim();
    const mmMatch = /^([\d.]+)\s*mm/i.exec(tapeInfoText);
    const dpiMatch = /at\s*(\d+)\s*dpi/i.exec(tapeInfoText);
    const tapeMm = mmMatch
      ? Number(mmMatch[1])
      : Number(state.tape?.effective_width_mm || state.tape?.width_mm || 12);
    const dpi = dpiMatch ? Number(dpiMatch[1]) : 180;
    const bitmapW = Number(preview.dataset.width || 0);
    const lengthMm = bitmapW > 0 ? (bitmapW / dpi) * 25.4 : 0;
    return {
      tapeMm: tapeMm > 0 ? tapeMm : 12,
      dpi: dpi > 0 ? dpi : 180,
      lengthMm,
    };
  }

  function renderRulerY(ruler, tapeMm, renderedH) {
    const h = Math.max(1, Math.round(renderedH));
    const w = 38;
    const axisX = w - 2;
    ruler.setAttribute('width', String(w));
    ruler.setAttribute('height', String(h));
    ruler.setAttribute('viewBox', `0 0 ${w} ${h}`);

    const mmPx = h / tapeMm;
    const show1mm = mmPx >= 3.0;
    const show5mm = mmPx >= 1.2;
    const parts = [];

    // Vertical spine
    parts.push(`<line x1="${axisX}" y1="0.5" x2="${axisX}" y2="${h - 0.5}" stroke-width="1"/>`);

    // Millimeter ticks from 0 to floor(tapeMm)
    const maxTick = Math.floor(tapeMm + 1e-6);
    for (let mm = 0; mm <= maxTick; mm++) {
      const is10 = mm % 10 === 0;
      const is5 = mm % 5 === 0;
      if (!is10 && !is5 && !show1mm) continue;
      if (!is10 && is5 && !show5mm) continue;
      const y = Math.min(h - 0.5, Math.max(0.5, Math.round(mm * mmPx) + 0.5));
      const len = is10 ? 11 : is5 ? 8 : 5;
      const sw = is10 ? 1.2 : 1;
      parts.push(`<line x1="${axisX - len}" y1="${y}" x2="${axisX}" y2="${y}" stroke-width="${sw}"/>`);
    }

    // Exact end cap for fractional widths like 3.5 mm
    if (Math.abs(tapeMm - maxTick) > 0.05) {
      parts.push(`<line x1="${axisX - 11}" y1="${h - 0.5}" x2="${axisX}" y2="${h - 0.5}" stroke-width="1.2"/>`);
    }

    // Minimal numeric scale labels without overlap
    if (h >= 24) {
      const topY = 8;
      const botY = h - 2;
      const textX = axisX - 13;
      parts.push(`<text x="${textX}" y="${topY}" text-anchor="end">0</text>`);
      const endLabel = `${tapeMm}mm`;
      if (botY - topY >= 12) {
        parts.push(`<text x="${textX}" y="${botY}" text-anchor="end">${esc(endLabel)}</text>`);
      }
      for (let mm = 10; mm < tapeMm - 1; mm += 10) {
        const ly = Math.round(mm * mmPx) + 3;
        if (ly - topY >= 11 && botY - ly >= 11) {
          parts.push(`<text x="${textX}" y="${ly}" text-anchor="end">${mm}</text>`);
        }
      }
    }

    ruler.innerHTML = parts.join('');
  }

  function applyZoomAndRuler() {
    const preview = document.getElementById('preview');
    const tapeEl = preview?.closest('.tape');
    const ruler = document.getElementById('pm-ruler-y');
    const readout = document.getElementById('pm-zoom-readout');
    const btn100 = document.getElementById('pm-zoom-100');
    const btnFit = document.getElementById('pm-zoom-fit');
    if (!preview || !tapeEl || !ruler) return;

    const { tapeMm, dpi, lengthMm } = readLabelMetrics(preview);
    const actualH = Math.max(1, tapeMm * CSS_PX_PER_MM);
    const fallbackLengthMm = preview.width > 0 ? (preview.width / dpi) * 25.4 : tapeMm * 2;
    const actualW = Math.max(1, (lengthMm > 0 ? lengthMm : fallbackLengthMm) * CSS_PX_PER_MM);

    let renderedH;
    if (zoomState.mode === 'manual') {
      tapeEl.classList.add('pm-zoomed');
      const targetW = Math.max(1, Math.round(actualW * zoomState.zoom));
      const targetH = Math.max(1, Math.round(actualH * zoomState.zoom));
      preview.style.width = `${targetW}px`;
      preview.style.height = `${targetH}px`;
      renderedH = targetH;
      zoomState.effectiveZoom = zoomState.zoom;
      if (readout) readout.textContent = `${Math.round(zoomState.zoom * 100)}%`;
    } else {
      tapeEl.classList.remove('pm-zoomed');
      preview.style.width = '';
      preview.style.height = '';
      const rect = preview.getBoundingClientRect();
      renderedH = rect.height > 0 ? rect.height : preview.height || actualH;
      zoomState.effectiveZoom = renderedH / actualH;
      if (readout) readout.textContent = `Fit (${Math.round(zoomState.effectiveZoom * 100)}%)`;
    }

    if (btnFit) btnFit.classList.toggle('active', zoomState.mode === 'fit');
    if (btn100) {
      btn100.classList.toggle('active', zoomState.mode === 'manual' && Math.abs(zoomState.zoom - 1.0) < 0.001);
    }

    renderRulerY(ruler, tapeMm, renderedH);
  }

  function scheduleZoomUpdate() {
    if (zoomState.rafPending) return;
    zoomState.rafPending = true;
    requestAnimationFrame(() => {
      zoomState.rafPending = false;
      applyZoomAndRuler();
    });
  }

  function stepZoom(direction) {
    const cur = zoomState.mode === 'manual' ? zoomState.zoom : zoomState.effectiveZoom;
    let next;
    if (direction > 0) {
      next = ZOOM_STEPS.find((z) => z > cur + 0.03) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1];
    } else {
      const reversed = [...ZOOM_STEPS].reverse();
      next = reversed.find((z) => z < cur - 0.03) ?? ZOOM_STEPS[0];
    }
    zoomState.mode = 'manual';
    zoomState.zoom = next;
    applyZoomAndRuler();
  }

  function buildPreviewTools() {
    const preview = document.getElementById('preview');
    const tapeEl = preview?.closest('.tape');
    const metaEnd = document.querySelector('.preview-card .meta-end');
    if (!preview || !tapeEl || !metaEnd || document.getElementById('pm-zoom-bar')) return;

    // Insert SVG ruler directly left of #preview inside .tape
    tapeEl.classList.add('pm-has-ruler');
    const ruler = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    ruler.id = 'pm-ruler-y';
    ruler.setAttribute('class', 'pm-ruler-y');
    ruler.setAttribute('aria-hidden', 'true');
    tapeEl.insertBefore(ruler, preview);

    // Insert zoom controls inside .meta-end
    const zoomBar = document.createElement('div');
    zoomBar.id = 'pm-zoom-bar';
    zoomBar.className = 'pm-zoom-bar';
    zoomBar.setAttribute('role', 'group');
    zoomBar.setAttribute('aria-label', 'Preview zoom');
    zoomBar.innerHTML = `
      <button type="button" class="pm-zoom-btn" id="pm-zoom-out" title="Zoom out" aria-label="Zoom out">−</button>
      <button type="button" class="pm-zoom-btn" id="pm-zoom-100" title="Actual physical label size (100%)">100%</button>
      <button type="button" class="pm-zoom-btn" id="pm-zoom-in" title="Zoom in" aria-label="Zoom in">+</button>
      <button type="button" class="pm-zoom-btn active" id="pm-zoom-fit" title="Fit label to preview box">Fit</button>
      <span class="pm-zoom-readout" id="pm-zoom-readout">Fit</span>
    `;
    const lengthInfo = document.getElementById('length-info');
    if (lengthInfo) metaEnd.insertBefore(zoomBar, lengthInfo);
    else metaEnd.appendChild(zoomBar);

    document.getElementById('pm-zoom-out').addEventListener('click', () => stepZoom(-1));
    document.getElementById('pm-zoom-in').addEventListener('click', () => stepZoom(1));
    document.getElementById('pm-zoom-100').addEventListener('click', () => {
      zoomState.mode = 'manual';
      zoomState.zoom = 1.0;
      applyZoomAndRuler();
    });
    document.getElementById('pm-zoom-fit').addEventListener('click', () => {
      zoomState.mode = 'fit';
      applyZoomAndRuler();
    });

    const mo = new MutationObserver(scheduleZoomUpdate);
    mo.observe(preview, { attributes: true, attributeFilter: ['width', 'height', 'data-width', 'data-height'] });
    const tapeInfo = document.getElementById('tape-info');
    if (tapeInfo) {
      mo.observe(tapeInfo, { childList: true, characterData: true, subtree: true });
    }
    if (typeof ResizeObserver !== 'undefined') {
      new ResizeObserver(scheduleZoomUpdate).observe(tapeEl);
    }

    scheduleZoomUpdate();
  }

  document.addEventListener('DOMContentLoaded', () => {
    buildUi();
    buildPreviewTools();
    refreshAll(false);
    // Support deep-linking from MCP approval URL (e.g. /?queue=1)
    const params = new URLSearchParams(window.location.search);
    if (params.get('queue') === '1') {
      refreshAll(false).then(() => openDialog('jobs'));
    }
    setInterval(refreshJobs, 5000);
  });
})();
