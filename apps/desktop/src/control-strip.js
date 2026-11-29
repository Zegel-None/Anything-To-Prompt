(function () {
  const tauri = window.__TAURI__;
  const invoke = tauri && tauri.core && typeof tauri.core.invoke === 'function'
    ? (cmd, args) => tauri.core.invoke(cmd, args)
    : () => Promise.resolve(null);
  const listen = tauri && tauri.event && typeof tauri.event.listen === 'function'
    ? (ev, cb) => tauri.event.listen(ev, cb)
    : () => Promise.resolve(() => {});

  const hostsRow = document.getElementById('hostsRow');
  const btnOrient = document.getElementById('btnOrient');
  const btnDockSide = document.getElementById('btnDockSide');
  const btnTopmost = document.getElementById('btnTopmost');
  const btnRestore = document.getElementById('btnRestore');
  const btnSettings = document.getElementById('btnSettings');
  const btnHide = document.getElementById('btnHide');
  const dragGrip = document.getElementById('dragGrip');
  const toastBanner = document.getElementById('toastBanner');
  const settingsPopover = document.getElementById('settingsPopover');
  const verLabel = document.getElementById('verLabel');
  const selOutputTarget = document.getElementById('selOutputTarget');
  const chkTray = document.getElementById('chkTray');
  const chkAutostart = document.getElementById('chkAutostart');
  const chkHideCap = document.getElementById('chkHideCap');
  const customHostList = document.getElementById('customHostList');

  let state = null;
  let settingsOpen = false;
  let dragging = false;
  let toastTimer = null;

  function showToast(text, isError) {
    if (!text) return;
    toastBanner.textContent = text;
    toastBanner.className = 'toast-banner show' + (isError ? ' err' : '');
    if (!settingsOpen) {
      invoke('orch_set_strip_expanded', { expanded: true, heightDip: 74 }).catch(() => {});
    }
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastBanner.className = 'toast-banner';
      if (!settingsOpen) {
        invoke('orch_set_strip_expanded', { expanded: false, heightDip: 38 }).catch(() => {});
      }
    }, 2400);
  }

  function renderState(snap) {
    if (!snap) return;
    state = snap;
    hostsRow.innerHTML = '';
    const hosts = Array.isArray(snap.hosts) ? snap.hosts : [];

    for (const h of hosts) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'host-pill' + (h.isActive ? ' active' : '') + (h.running ? ' running' : '');
      btn.style.setProperty('--accent', h.accent || '#60a5fa');
      btn.title = h.running
        ? `${h.label}（运行中 · ${h.windowCount} 个窗口；右键可循环换绑）`
        : `${h.label}（点击自动启动并切换）`;

      const dot = document.createElement('span');
      dot.className = 'host-dot';
      btn.appendChild(dot);

      const lbl = document.createElement('span');
      lbl.textContent = h.shortLabel || h.label;
      btn.appendChild(lbl);

      if (h.windowCount > 1) {
        const badge = document.createElement('span');
        badge.className = 'win-badge';
        badge.textContent = String(h.windowCount);
        btn.appendChild(badge);
      }

      btn.addEventListener('click', () => {
        invoke('orch_switch_host', { hostId: h.id })
          .then(renderState)
          .catch((err) => showToast(String(err), true));
      });

      btn.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        invoke('orch_rebind_next_window', { hostId: h.id })
          .then((next) => {
            renderState(next);
            showToast(`已换绑 ${h.label} 窗口`, false);
          })
          .catch((err) => showToast(String(err), true));
      });

      hostsRow.appendChild(btn);
    }

    const isVert = snap.orientation === 'vertical';
    btnOrient.textContent = isVert ? '竖版' : '横版';
    btnOrient.classList.toggle('on', isVert);

    btnDockSide.style.display = isVert ? 'inline-flex' : 'none';
    btnDockSide.textContent = snap.dockSide === 'left' ? '贴左' : '贴右';
    btnDockSide.classList.toggle('on', isVert);

    btnTopmost.classList.toggle('on', Boolean(snap.topmost));
  }

  function renderCustomHosts(list) {
    customHostList.innerHTML = '';
    const items = Array.isArray(list) ? list : [];
    if (!items.length) {
      const empty = document.createElement('div');
      empty.className = 'hint';
      empty.textContent = '暂无自定义原生应用（可添加 Cursor / Trae / Windsurf 等）。';
      customHostList.appendChild(empty);
      return;
    }
    for (const item of items) {
      const row = document.createElement('div');
      row.className = 'custom-item';
      const info = document.createElement('span');
      info.textContent = `${item.label} (${item.exeName})`;
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'ctrl-btn danger';
      del.textContent = '移除';
      del.addEventListener('click', () => {
        invoke('orch_remove_custom_host', { id: item.id })
          .then((nextList) => {
            renderCustomHosts(nextList);
            return invoke('orch_get_state');
          })
          .then(renderState)
          .catch((err) => showToast(String(err), true));
      });
      row.appendChild(info);
      row.appendChild(del);
      customHostList.appendChild(row);
    }
  }

  function loadSettings() {
    invoke('app_get_settings').then((snap) => {
      if (!snap) return;
      verLabel.textContent = 'v' + (snap.version || '0.10.0') + (snap.dshStatus ? ' · ' + snap.dshStatus : '');
      const cfg = snap.config || {};
      selOutputTarget.value = cfg.outputTarget || 'dsh';
      chkTray.checked = Boolean(cfg.showTrayIcon);
      chkAutostart.checked = Boolean(cfg.autostart);
      chkHideCap.checked = Boolean(cfg.hideFromScreenCapture);
      renderCustomHosts(cfg.customNativeHosts || []);
    }).catch(() => {});
  }

  function setSettingsOpen(open) {
    settingsOpen = open;
    settingsPopover.classList.toggle('open', open);
    btnSettings.classList.toggle('on', open);
    invoke('orch_set_strip_expanded', { expanded: open, heightDip: open ? 430 : 38 }).catch(() => {});
    if (open) {
      loadSettings();
    }
  }

  btnOrient.addEventListener('click', () => {
    invoke('orch_toggle_orientation', { orientation: null })
      .then(renderState)
      .catch((err) => showToast(String(err), true));
  });

  btnDockSide.addEventListener('click', () => {
    const nextSide = state && state.dockSide === 'left' ? 'right' : 'left';
    invoke('orch_set_dock_side', { side: nextSide })
      .then(renderState)
      .catch((err) => showToast(String(err), true));
  });

  btnTopmost.addEventListener('click', () => {
    invoke('orch_toggle_topmost', { topmost: null })
      .then(renderState)
      .catch(() => {});
  });

  btnRestore.addEventListener('click', () => {
    setSettingsOpen(false);
    invoke('orch_restore_host', { hostId: null })
      .then(renderState)
      .catch(() => {});
  });

  btnSettings.addEventListener('click', () => {
    setSettingsOpen(!settingsOpen);
  });

  btnHide.addEventListener('click', () => {
    setSettingsOpen(false);
    invoke('orch_hide').then(renderState).catch(() => {});
  });

  // Lockstep drag handle (moves active native window + control strip smoothly)
  dragGrip.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    dragging = true;
    invoke('orch_drag_begin').catch(() => {});
  });

  window.addEventListener('mousemove', () => {
    if (!dragging) return;
    invoke('orch_drag_step').catch(() => {});
  });

  function stopDrag() {
    if (!dragging) return;
    dragging = false;
    invoke('orch_drag_end').catch(() => {});
  }
  window.addEventListener('mouseup', stopDrag);
  window.addEventListener('blur', stopDrag);

  selOutputTarget.addEventListener('change', () => {
    invoke('app_update_settings', { patch: { outputTarget: selOutputTarget.value } }).catch(() => {});
  });
  chkTray.addEventListener('change', () => {
    invoke('app_update_settings', { patch: { showTrayIcon: chkTray.checked } }).catch(() => {});
  });
  chkAutostart.addEventListener('change', () => {
    invoke('app_update_settings', { patch: { autostart: chkAutostart.checked } }).catch(() => {});
  });
  chkHideCap.addEventListener('change', () => {
    invoke('app_update_settings', { patch: { hideFromScreenCapture: chkHideCap.checked } }).catch(() => {});
  });

  document.getElementById('btnAddCustom').addEventListener('click', () => {
    const label = document.getElementById('inpCustomLabel').value.trim();
    const exeName = document.getElementById('inpCustomExe').value.trim();
    const titleContains = document.getElementById('inpCustomTitle').value.trim();
    const launchCmd = document.getElementById('inpCustomLaunch').value.trim();
    if (!exeName) {
      showToast('请填写进程名（例如 Cursor.exe）', true);
      return;
    }
    const id = (label || exeName.replace(/\.exe$/i, '')).toLowerCase().replace(/[^a-z0-9_-]+/g, '_');
    invoke('orch_upsert_custom_host', {
      profile: {
        id,
        label: label || exeName.replace(/\.exe$/i, ''),
        exeName,
        titleContains,
        launchCmd,
        accent: '#38bdf8',
      },
    })
      .then((nextList) => {
        document.getElementById('inpCustomLabel').value = '';
        document.getElementById('inpCustomExe').value = '';
        document.getElementById('inpCustomTitle').value = '';
        document.getElementById('inpCustomLaunch').value = '';
        renderCustomHosts(nextList);
        showToast('已添加自定义原生 AI 应用', false);
        return invoke('orch_get_state');
      })
      .then(renderState)
      .catch((err) => showToast(String(err), true));
  });

  document.getElementById('btnReconnectDsh').addEventListener('click', () => {
    invoke('app_settings_action', { action: 'reconnect_dsh' }).catch(() => {});
    showToast('正在重新连接 DSH…', false);
  });
  document.getElementById('btnOpenCaptures').addEventListener('click', () => {
    invoke('app_settings_action', { action: 'open_captures' }).catch(() => {});
  });
  document.getElementById('btnOpenConfig').addEventListener('click', () => {
    invoke('app_settings_action', { action: 'open_config' }).catch(() => {});
  });
  document.getElementById('btnQuitAtp').addEventListener('click', () => {
    invoke('app_settings_action', { action: 'quit' }).catch(() => {});
  });

  listen('orch:state', (ev) => {
    if (ev && ev.payload) renderState(ev.payload);
  });
  listen('orch:toast', (ev) => {
    if (ev && ev.payload && ev.payload.text) {
      showToast(ev.payload.text, Boolean(ev.payload.error));
    }
  });

  invoke('orch_get_state').then(renderState).catch(() => {});
})();
