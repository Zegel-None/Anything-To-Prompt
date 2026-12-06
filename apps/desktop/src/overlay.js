// Anything-to-Prompt — Click-through Selection Overlay Canvas
// (Restrained Blue Light Trail + Apple-Blue Glow Hover + 1s Background Dwell Ring + Stroke)
(function () {
  const canvas = document.getElementById('cv');
  const ctx = canvas ? canvas.getContext('2d') : null;
  const toastEl = document.getElementById('toast');

  function resolveScale(rawScale) {
    if (typeof rawScale === 'number' && Number.isFinite(rawScale) && rawScale > 0) {
      return rawScale;
    }
    const dpr = window.devicePixelRatio;
    return typeof dpr === 'number' && Number.isFinite(dpr) && dpr > 0 ? dpr : 1;
  }

  function resolveEffectiveScale(rawEffectiveScale, rawScale) {
    if (
      typeof rawEffectiveScale === 'number' &&
      Number.isFinite(rawEffectiveScale) &&
      rawEffectiveScale > 0
    ) {
      return rawEffectiveScale;
    }
    return resolveScale(rawScale);
  }

  const TRAIL_TTL_MS = 95; // Short, restrained silky trail
  const MAX_TRAIL_POINTS = 12;

  const BG_DWELL_MS = 1000; // 1s stationary dwell required before showing background blue box
  const BG_RING_SHOW_AFTER_MS = 100; // Filter quick cursor sweeps between foreground elements
  const BG_DWELL_JITTER_SQ = 100; // 10px physical tolerance for natural hand micro-tremor

  const initialScale = resolveScale(window.devicePixelRatio);
  const state = {
    active: false,
    monX: 0,
    monY: 0,
    monW: 0,
    monH: 0,
    scale: initialScale,
    effectiveScale: initialScale,
    cursor: null,
    trail: [],
    hover: null,
    dwell: null, // { key, originX, originY, startTs, durationMs, unlocked, backendDriven }
    liveStroke: [],
    liveStrokeColor: 'blue', // 'blue' (left-drag box/lasso) | 'red' (right-drag doodle screenshot)
    blueGesture: {
      mode: 'box', // 'box' | 'lasso' — authoritative from backend `gestureMode` (fallback: classifyBlueGesture)
      morphStartTs: 0,
      lastBox: null, // { x, y, w, h } in CSS coords for smooth 160ms box -> lasso morph
    },
    liveDrag: null, // { mode: 'word_text' | 'excel_box', start: {x,y}, end: {x,y} }
    pickedItems: [],
    activeOwnerHwnd: 0,
    removedPickIds: new Set(),
    frozenBackdrop: null, // { img, loaded, originX, originY, w, h, reason }
    toastTimer: null,
    rafId: 0,
    scoutPulse: null, // { tier: 1|2, x, y, startTs } — subtle cursor wake ripple (no yellow water!)
    scan: {
      active: false, // True when Dose 2 revealed photo cutouts or expanded submenu items
      revealed: [], // [{ key, rect, polygon, semanticKind, revealedAt, label, isExpandable }]
      revealedSet: new Set(),
    },
  };

  let lastScanSnapshotForCompose = null; // Preserved briefly across pen:hide so red-doodle captures active cutouts

  function snapshotScanForCompose() {
    if (!state.scan.active || state.scan.revealed.length === 0) return;
    lastScanSnapshotForCompose = {
      ts: performance.now(),
      monX: state.monX,
      monY: state.monY,
      scale: getEffectiveScale(),
      revealed: state.scan.revealed.map((it) => ({
        rect: it.rect,
        polygon: it.polygon || null,
        label: it.label || '',
        semanticKind: it.semanticKind || 'ui',
        isExpandable: Boolean(it.isExpandable),
      })),
    };
  }

  function clearScanLayer() {
    if (state.scan.active) {
      snapshotScanForCompose();
    }
    state.scan.active = false;
    state.scan.revealed = [];
    state.scan.revealedSet = new Set();
  }

  function drawScanInspectionLayer(now) {
    if (!state.scan.active || state.scan.revealed.length === 0) return;

    // Draw Dose 2 revealed organic photo cutouts & expanded submenu items
    for (const item of state.scan.revealed) {
      const elapsed = now - item.revealedAt;
      if (elapsed < 0) continue;
      const rawT = Math.min(1, elapsed / 340);
      const c1 = 1.70158;
      const c3 = c1 + 1;
      const ease = 1 + c3 * Math.pow(rawT - 1, 3) + c1 * Math.pow(rawT - 1, 2);
      const scale = 0.92 + 0.08 * ease;

      const isPhoto = item.semanticKind === 'photo_object';
      const isVlmFixed = item.semanticKind === 'ui_vlm_fixed';
      const isMenu = item.semanticKind === 'menu_item';

      if (Array.isArray(item.polygon) && item.polygon.length >= 3) {
        const cssPts = item.polygon.map((pt) => toCssPt(pt[0], pt[1]));
        let minY = cssPts[0].y;
        let topX = cssPts[0].x;
        ctx.save();
        ctx.beginPath();
        ctx.moveTo(cssPts[0].x, cssPts[0].y);
        for (let i = 1; i < cssPts.length; i += 1) {
          ctx.lineTo(cssPts[i].x, cssPts[i].y);
          if (cssPts[i].y < minY) {
            minY = cssPts[i].y;
            topX = cssPts[i].x;
          }
        }
        ctx.closePath();
        const whiteAlpha = 0.22 * (1 - rawT * 0.65);
        ctx.fillStyle = `rgba(224, 242, 254, ${whiteAlpha.toFixed(3)})`;
        ctx.strokeStyle = '#22d3ee';
        ctx.shadowColor = 'rgba(14, 165, 233, 0.92)';
        ctx.shadowBlur = 12 + 6 * (1 - rawT);
        ctx.lineWidth = 2.1;
        ctx.lineJoin = 'round';
        ctx.fill();
        ctx.stroke();
        ctx.restore();

        if (item.label) {
          drawCompactSemanticTag(topX, Math.max(10, minY - 22), item.label, '#0284c7');
        }
        continue;
      }

      const r = toCssRect(item.rect);
      if (!r || r.w <= 2 || r.h <= 2) continue;
      const cx = r.x + r.w / 2;
      const cy = r.y + r.h / 2;
      const bw = Math.max(4, r.w * scale);
      const bh = Math.max(4, r.h * scale);
      const bx = cx - bw / 2;
      const by = cy - bh / 2;

      const rippleT = Math.min(1, elapsed / 440);
      if (rippleT < 1) {
        const expand = 12 * rippleT;
        ctx.save();
        ctx.strokeStyle = isVlmFixed
          ? `rgba(192, 132, 252, ${(0.72 * (1 - rippleT)).toFixed(3)})`
          : `rgba(125, 211, 252, ${(0.68 * (1 - rippleT)).toFixed(3)})`;
        ctx.lineWidth = Math.max(0.8, 2.0 * (1 - rippleT));
        ctx.beginPath();
        ctx.roundRect(bx - expand, by - expand, bw + expand * 2, bh + expand * 2, 7 + expand * 0.5);
        ctx.stroke();
        ctx.restore();
      }

      ctx.save();
      const whiteAlpha = 0.22 * (1 - rawT * 0.65);
      ctx.fillStyle = `rgba(255, 255, 255, ${whiteAlpha.toFixed(3)})`;
      ctx.strokeStyle = isVlmFixed ? '#818cf8' : isMenu ? '#38bdf8' : '#60a5fa';
      ctx.shadowColor = isVlmFixed ? 'rgba(129, 140, 248, 0.90)' : 'rgba(0, 140, 255, 0.85)';
      ctx.shadowBlur = 10 + 6 * (1 - rawT);
      ctx.lineWidth = isPhoto || isVlmFixed ? 2.0 : 1.7;
      ctx.beginPath();
      ctx.roundRect(bx, by, bw, bh, 6);
      ctx.fill();
      ctx.stroke();
      ctx.restore();

      if ((isPhoto || isMenu) && item.label) {
        drawCompactSemanticTag(bx + 6, Math.max(10, by - 20), item.label, '#0284c7');
      }
    }
  }

  function drawCompactSemanticTag(x, y, text, accent) {
    const vp = getLogicalViewport();
    ctx.save();
    ctx.font = '600 11px system-ui, -apple-system, "Segoe UI", "PingFang SC", sans-serif';
    const padX = 7;
    const h = 19;
    const w = Math.ceil(ctx.measureText(text).width) + padX * 2;
    const cx = Math.max(6, Math.min(vp.w - w - 6, x));
    const cy = Math.max(6, Math.min(vp.h - h - 6, y));
    ctx.fillStyle = 'rgba(15, 23, 42, 0.86)';
    ctx.strokeStyle = accent || '#38bdf8';
    ctx.lineWidth = 1.1;
    ctx.beginPath();
    ctx.roundRect(cx, cy, w, h, 999);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = '#e0f2fe';
    ctx.textBaseline = 'middle';
    ctx.fillText(text, cx + padX, cy + h / 2 + 0.5);
    ctx.restore();
  }

  // Mirrors Rust `classify_blue_gesture`: monotonic diagonal drag -> 'box';
  // curving, reversing, or looping trajectory -> 'lasso'.
  function classifyBlueGesture(points) {
    if (!Array.isArray(points) || points.length < 3) return 'box';
    const start = points[0];
    const end = points[points.length - 1];
    const dxTotal = end.x - start.x;
    const dyTotal = end.y - start.y;
    const chord = Math.hypot(dxTotal, dyTotal);

    let arcLen = 0;
    let minX = start.x;
    let maxX = start.x;
    let minY = start.y;
    let maxY = start.y;
    for (let i = 1; i < points.length; i += 1) {
      const a = points[i - 1];
      const b = points[i];
      arcLen += Math.hypot(b.x - a.x, b.y - a.y);
      if (b.x < minX) minX = b.x;
      if (b.x > maxX) maxX = b.x;
      if (b.y < minY) minY = b.y;
      if (b.y > maxY) maxY = b.y;
    }

    if (arcLen < 36) return 'box';
    if (chord < 24) return 'lasso';

    const maxOvershoot = Math.max(
      maxX - Math.max(start.x, end.x),
      Math.min(start.x, end.x) - minX,
      maxY - Math.max(start.y, end.y),
      Math.min(start.y, end.y) - minY,
    );
    if (maxOvershoot > 26) return 'lasso';

    const straightness = chord / Math.max(arcLen, 1);
    if (straightness < 0.80) return 'lasso';

    let maxPerp = 0;
    for (let i = 1; i < points.length - 1; i += 1) {
      const p = points[i];
      const cross = Math.abs((p.x - start.x) * dyTotal - (p.y - start.y) * dxTotal);
      const perp = cross / chord;
      if (perp > maxPerp) maxPerp = perp;
    }
    if (maxPerp > 34 && maxPerp / chord > 0.24) return 'lasso';

    return 'box';
  }

  function normalizeGestureMode(raw) {
    if (raw === 'box' || raw === 'lasso') return raw;
    return null;
  }

  // Strictly obeys backend `gestureMode` ("box" | "lasso") when present;
  // falls back to local `classifyBlueGesture(pts)` only when `gestureMode` is absent.
  function resolveBlueGestureMode(payload, pts) {
    const backendMode =
      payload && typeof payload === 'object' ? normalizeGestureMode(payload.gestureMode) : null;
    if (backendMode !== null) {
      return backendMode;
    }
    return classifyBlueGesture(pts);
  }

  function normalizeOwnerHwnd(raw) {
    const n = Number(raw);
    return Number.isFinite(n) && n !== 0 ? n : 0;
  }

  function isPickedItemVisibleForOwner(item, activeOwnerHwnd) {
    if (!item) return false;
    if (item.ownerIsOwnApp === true) return true;
    const itemOwner = normalizeOwnerHwnd(item.ownerHwnd);
    const activeOwner = normalizeOwnerHwnd(activeOwnerHwnd);
    if (itemOwner === 0 || activeOwner === 0) return true;
    return itemOwner === activeOwner;
  }

  function renumberSyncedPickedItems(items, activeIds) {
    if (!Array.isArray(items) || items.length === 0 || !Array.isArray(activeIds)) {
      return items;
    }
    const posMap = new Map();
    for (let i = 0; i < activeIds.length; i += 1) {
      posMap.set(String(activeIds[i]), i + 1);
    }
    let inFlightSeq = activeIds.length;
    return items.map((it) => {
      if (!it || typeof it.id !== 'string' || it.id.length === 0) {
        return it;
      }
      if (posMap.has(it.id)) {
        return { ...it, n: posMap.get(it.id) };
      }
      inFlightSeq += 1;
      return { ...it, n: inFlightSeq };
    });
  }

  function syncPickedItems(items, payload, removedIdsSet) {
    if (!Array.isArray(items)) return [];
    if (payload && payload.clearAll === true) {
      return [];
    }
    const removedId =
      payload && typeof payload.removedId === 'string' && payload.removedId.length > 0
        ? payload.removedId
        : null;
    if (removedId !== null) {
      if (removedIdsSet && typeof removedIdsSet.add === 'function') {
        removedIdsSet.add(removedId);
      }
      const filtered = items.filter(
        (it) => !(it && typeof it.id === 'string' && it.id === removedId),
      );
      return Array.isArray(payload.activeIds)
        ? renumberSyncedPickedItems(filtered, payload.activeIds)
        : filtered;
    }
    if (payload && Array.isArray(payload.activeIds)) {
      const activeSet = new Set(payload.activeIds.map(String));
      const filtered = items.filter(
        (it) => !(it && typeof it.id === 'string' && it.id.length > 0) || activeSet.has(it.id),
      );
      return renumberSyncedPickedItems(filtered, payload.activeIds);
    }
    return items;
  }

  function readGeomPoint(pt) {
    if (Array.isArray(pt) && pt.length >= 2) {
      const x = Number(pt[0]);
      const y = Number(pt[1]);
      if (Number.isFinite(x) && Number.isFinite(y)) return { x, y };
    } else if (pt && typeof pt === 'object') {
      const x = Number(pt.x);
      const y = Number(pt.y);
      if (Number.isFinite(x) && Number.isFinite(y)) return { x, y };
    }
    return null;
  }

  function isValidScreenRect(r) {
    return Boolean(
      r &&
        typeof r === 'object' &&
        typeof r.x === 'number' &&
        Number.isFinite(r.x) &&
        typeof r.y === 'number' &&
        Number.isFinite(r.y) &&
        typeof r.w === 'number' &&
        Number.isFinite(r.w) &&
        r.w > 0 &&
        typeof r.h === 'number' &&
        Number.isFinite(r.h) &&
        r.h > 0,
    );
  }

  function hasValidGeometry(geom) {
    if (!geom || typeof geom !== 'object' || typeof geom.shape !== 'string') return false;
    switch (geom.shape) {
      case 'rect':
        return isValidScreenRect(geom.rect);
      case 'rotated_rect':
        return (
          typeof geom.cx === 'number' &&
          Number.isFinite(geom.cx) &&
          typeof geom.cy === 'number' &&
          Number.isFinite(geom.cy) &&
          typeof geom.w === 'number' &&
          Number.isFinite(geom.w) &&
          geom.w > 0 &&
          typeof geom.h === 'number' &&
          Number.isFinite(geom.h) &&
          geom.h > 0 &&
          typeof geom.angle_deg === 'number' &&
          Number.isFinite(geom.angle_deg)
        );
      case 'polyline':
        return (
          Array.isArray(geom.points) &&
          geom.points.some((pt) => readGeomPoint(pt) !== null)
        );
      case 'edge_chain_3d': {
        const hasChain =
          Array.isArray(geom.chains) &&
          geom.chains.some(
            (ch) =>
              Array.isArray(ch) &&
              ch.filter((pt) => readGeomPoint(pt) !== null).length >= 2,
          );
        return hasChain || readGeomPoint(geom.anchor) !== null;
      }
      case 'multi_node':
        return Array.isArray(geom.nodes) && geom.nodes.some((nr) => isValidScreenRect(nr));
      default:
        return false;
    }
  }

  function getEffectiveScale() {
    return resolveEffectiveScale(state.effectiveScale, state.scale);
  }

  function getLogicalViewport() {
    const eff = getEffectiveScale();
    if (canvas && canvas.width > 0 && canvas.height > 0) {
      return {
        w: canvas.width / eff,
        h: canvas.height / eff,
      };
    }
    const dpr = resolveScale(window.devicePixelRatio);
    const w = window.innerWidth || 1920;
    const h = window.innerHeight || 1080;
    return {
      w: (w * dpr) / eff,
      h: (h * dpr) / eff,
    };
  }

  function applyMonitorSpace(p, opts) {
    if (!p || typeof p !== 'object') return false;
    const resetScale = Boolean(opts && opts.resetScale);
    let changed = false;
    const mr = p.monitorRect;
    if (mr && typeof mr === 'object') {
      const hasDims = mr.w !== undefined || mr.h !== undefined;
      const validDims =
        typeof mr.w === 'number' &&
        Number.isFinite(mr.w) &&
        mr.w > 0 &&
        typeof mr.h === 'number' &&
        Number.isFinite(mr.h) &&
        mr.h > 0;
      // Ignore zero-sized default ScreenRects ({ x: 0, y: 0, w: 0, h: 0 }) on incremental events
      if (resetScale || !hasDims || validDims) {
        if (typeof mr.x === 'number' && Number.isFinite(mr.x) && mr.x !== state.monX) {
          state.monX = mr.x;
          changed = true;
        }
        if (typeof mr.y === 'number' && Number.isFinite(mr.y) && mr.y !== state.monY) {
          state.monY = mr.y;
          changed = true;
        }
        if (validDims) {
          if (mr.w !== state.monW) {
            state.monW = mr.w;
            changed = true;
          }
          if (mr.h !== state.monH) {
            state.monH = mr.h;
            changed = true;
          }
        }
      }
    }
    if (resetScale) {
      const rawScale = p.scale !== undefined ? p.scale : p.monitorScale;
      const nextScale = resolveScale(rawScale);
      const nextEff = resolveEffectiveScale(p.effectiveScale, rawScale);
      if (nextScale !== state.scale || nextEff !== state.effectiveScale) {
        state.scale = nextScale;
        state.effectiveScale = nextEff;
        changed = true;
      }
    } else {
      const validRawScale =
        typeof p.scale === 'number' && Number.isFinite(p.scale) && p.scale > 0
          ? p.scale
          : typeof p.monitorScale === 'number' && Number.isFinite(p.monitorScale) && p.monitorScale > 0
            ? p.monitorScale
            : null;
      const validEffScale =
        typeof p.effectiveScale === 'number' &&
        Number.isFinite(p.effectiveScale) &&
        p.effectiveScale > 0
          ? p.effectiveScale
          : null;
      if (validRawScale !== null || validEffScale !== null) {
        const nextScale = validRawScale !== null ? validRawScale : state.scale;
        const nextEff = validEffScale !== null ? validEffScale : nextScale;
        if (nextScale !== state.scale || nextEff !== state.effectiveScale) {
          state.scale = nextScale;
          state.effectiveScale = nextEff;
          changed = true;
        }
      }
    }
    return changed;
  }

  function resolveDwellDurationMs(rawDurationMs, fallbackMs) {
    if (
      typeof rawDurationMs === 'number' &&
      Number.isFinite(rawDurationMs) &&
      rawDurationMs > 0
    ) {
      return rawDurationMs;
    }
    return typeof fallbackMs === 'number' && Number.isFinite(fallbackMs) && fallbackMs > 0
      ? fallbackMs
      : BG_DWELL_MS;
  }

  function resolveBackendDwellStartTs(rawStartAt, nowPerf) {
    if (typeof rawStartAt !== 'number' || !Number.isFinite(rawStartAt) || rawStartAt <= 0) {
      return null;
    }
    // Unix epoch milliseconds (>= 2001-09-09) -> project onto performance.now() clock
    if (rawStartAt >= 1e12 && typeof Date !== 'undefined' && typeof Date.now === 'function') {
      return rawStartAt - (Date.now() - nowPerf);
    }
    return rawStartAt;
  }

  function hasBackendDwellFields(p) {
    if (!p || typeof p !== 'object') return false;
    return (
      (typeof p.dwellStartAt === 'number' && Number.isFinite(p.dwellStartAt) && p.dwellStartAt > 0) ||
      (typeof p.dwellDurationMs === 'number' && Number.isFinite(p.dwellDurationMs) && p.dwellDurationMs > 0) ||
      typeof p.dwellUnlocked === 'boolean'
    );
  }

  function syncDwellFromHoverPayload(h, curPt, nowPerf) {
    if (!h || h.kind !== 'background' || !h.targetKey || h.dwellAllowed === false) {
      state.dwell = null;
      return;
    }
    const backendFields = hasBackendDwellFields(h);
    const backendStartTs = resolveBackendDwellStartTs(h.dwellStartAt, nowPerf);
    const hasUnlocked = typeof h.dwellUnlocked === 'boolean';
    const nextDurationMs = resolveDwellDurationMs(
      h.dwellDurationMs,
      state.dwell && state.dwell.key === h.targetKey ? state.dwell.durationMs : BG_DWELL_MS,
    );

    if (!state.dwell || state.dwell.key !== h.targetKey) {
      state.dwell = {
        key: h.targetKey,
        originX: curPt.x,
        originY: curPt.y,
        startTs: backendStartTs !== null ? backendStartTs : nowPerf,
        durationMs: nextDurationMs,
        unlocked: hasUnlocked ? h.dwellUnlocked : false,
        backendDriven: backendFields,
      };
      return;
    }

    state.dwell.durationMs = nextDurationMs;
    if (backendStartTs !== null) {
      state.dwell.startTs = backendStartTs;
      state.dwell.originX = curPt.x;
      state.dwell.originY = curPt.y;
      state.dwell.backendDriven = true;
    }
    if (hasUnlocked) {
      state.dwell.unlocked = h.dwellUnlocked;
      state.dwell.backendDriven = true;
    }
  }

  function syncDwellFromCursorPayload(p, x, y, nowPerf) {
    if (!state.dwell || !hasBackendDwellFields(p)) return false;
    state.dwell.durationMs = resolveDwellDurationMs(p.dwellDurationMs, state.dwell.durationMs);
    const backendStartTs = resolveBackendDwellStartTs(p.dwellStartAt, nowPerf);
    if (backendStartTs !== null) {
      state.dwell.startTs = backendStartTs;
      state.dwell.originX = x;
      state.dwell.originY = y;
    }
    if (typeof p.dwellUnlocked === 'boolean') {
      state.dwell.unlocked = p.dwellUnlocked;
    }
    state.dwell.backendDriven = true;
    return true;
  }

  function syncCanvasSize() {
    if (!canvas || !ctx) return;
    const dpr = resolveScale(window.devicePixelRatio);
    const eff = getEffectiveScale();
    const w = window.innerWidth;
    const h = window.innerHeight;
    if (!(w > 0) || !(h > 0)) return;
    let targetW = Math.round(w * dpr);
    let targetH = Math.round(h * dpr);
    if (state.monW > 0 && Math.abs(targetW - state.monW) <= 2) {
      targetW = state.monW;
    }
    if (state.monH > 0 && Math.abs(targetH - state.monH) <= 2) {
      targetH = state.monH;
    }
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    // Use Rust's authoritative effectiveScale for the canvas transform so transient
    // WM_DPICHANGED lag in window.devicePixelRatio produces zero cross-monitor offset.
    ctx.setTransform(eff, 0, 0, eff, 0, 0);
  }

  function toCssPt(px, py) {
    const s = getEffectiveScale();
    return {
      x: (px - state.monX) / s,
      y: (py - state.monY) / s,
    };
  }

  function toCssRect(r) {
    if (!r) return null;
    const s = getEffectiveScale();
    return {
      x: (r.x - state.monX) / s,
      y: (r.y - state.monY) / s,
      w: r.w / s,
      h: r.h / s,
    };
  }

  function drawRoundedTag(x, y, text, isOk) {
    const vp = getLogicalViewport();
    ctx.save();
    ctx.font = '600 12px system-ui, -apple-system, "Segoe UI", "PingFang SC", sans-serif';
    const padX = 10;
    const h = 24;
    const w = Math.ceil(ctx.measureText(text).width) + padX * 2;
    const clampedX = Math.max(8, Math.min(vp.w - w - 8, x));
    const clampedY = Math.max(8, Math.min(vp.h - h - 8, y));

    ctx.shadowColor = isOk ? 'rgba(0, 136, 255, 0.42)' : 'rgba(245, 158, 11, 0.36)';
    ctx.shadowBlur = 10;
    ctx.fillStyle = isOk ? 'rgba(15, 23, 42, 0.86)' : 'rgba(69, 26, 3, 0.88)';
    ctx.beginPath();
    ctx.roundRect(clampedX, clampedY, w, h, 8);
    ctx.fill();

    ctx.shadowBlur = 0;
    ctx.strokeStyle = isOk ? 'rgba(125, 211, 252, 0.68)' : 'rgba(251, 191, 36, 0.68)';
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.fillStyle = isOk ? '#f0f9ff' : '#fef3c7';
    ctx.textBaseline = 'middle';
    ctx.fillText(text, clampedX + padX, clampedY + h / 2 + 0.5);
    ctx.restore();
  }

  function contrastTextColorForHex(hex) {
    if (typeof hex !== 'string') return '#ffffff';
    const clean = hex.trim().replace(/^#/, '');
    let r = 0;
    let g = 0;
    let b = 0;
    if (clean.length === 3) {
      r = parseInt(clean[0] + clean[0], 16);
      g = parseInt(clean[1] + clean[1], 16);
      b = parseInt(clean[2] + clean[2], 16);
    } else if (clean.length === 6) {
      r = parseInt(clean.slice(0, 2), 16);
      g = parseInt(clean.slice(2, 4), 16);
      b = parseInt(clean.slice(4, 6), 16);
    } else {
      return '#ffffff';
    }
    if (!Number.isFinite(r) || !Number.isFinite(g) || !Number.isFinite(b)) {
      return '#ffffff';
    }
    const luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
    return luma > 0.55 ? '#0f172a' : '#ffffff';
  }

  function chooseOptimalBadgePos(rect, viewW, viewH, radius, placed) {
    const r = Number.isFinite(radius) ? radius : 11;
    const minX = r + 3;
    const minY = r + 3;
    const maxX = Math.max(minX, (Number(viewW) || 1920) - r - 3);
    const maxY = Math.max(minY, (Number(viewH) || 1080) - r - 3);
    const x0 = Number(rect.x) || 0;
    const y0 = Number(rect.y) || 0;
    const x1 = x0 + Math.max(2, Number(rect.w) || 2);
    const y1 = y0 + Math.max(2, Number(rect.h) || 2);
    const off = Math.max(4, r - 3);
    const candidates = [
      [x1 + off, y0 - off + 2],
      [x0 - off, y0 - off + 2],
      [x1 + off, y1 + off - 2],
      [x0 - off, y1 + off - 2],
      [x1 - off - 2, y0 + off],
      [x0 + off + 2, y0 + off],
    ];
    const minSep = r * 2 + 4;
    const minSepSq = minSep * minSep;
    let best = {
      x: Math.max(minX, Math.min(maxX, x1)),
      y: Math.max(minY, Math.min(maxY, y0)),
    };
    let bestScore = Infinity;
    for (let idx = 0; idx < candidates.length; idx += 1) {
      const [rx, ry] = candidates[idx];
      const cx = Math.max(minX, Math.min(maxX, rx));
      const cy = Math.max(minY, Math.min(maxY, ry));
      let score = idx * 5 + (Math.abs(cx - rx) + Math.abs(cy - ry)) * 10;
      if (Array.isArray(placed)) {
        for (const p of placed) {
          const dx = cx - p.x;
          const dy = cy - p.y;
          const d2 = dx * dx + dy * dy;
          if (d2 < minSepSq) {
            score += 10000 + (minSepSq - d2);
          }
        }
      }
      if (score < bestScore) {
        bestScore = score;
        best = { x: cx, y: cy };
      }
    }
    return best;
  }

  function drawNumberBadge(cx, cy, n, color) {
    ctx.save();
    ctx.shadowColor = color;
    ctx.shadowBlur = 8;
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.arc(cx, cy, 11, 0, Math.PI * 2);
    ctx.fill();
    ctx.shadowBlur = 0;
    ctx.fillStyle = contrastTextColorForHex(color);
    ctx.font = '700 12px system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(String(n), cx, cy + 0.5);
    ctx.restore();
  }

  function drawMicroSomBadge(cx, cy, n, color) {
    ctx.save();
    ctx.fillStyle = color || '#0284c7';
    ctx.beginPath();
    ctx.arc(cx, cy, 8, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = contrastTextColorForHex(color || '#0284c7');
    ctx.font = '700 10px system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(String(n), cx, cy + 0.5);
    ctx.restore();
  }

  function drawDwellProgressRing(cssX, cssY, progress) {
    const vp = getLogicalViewport();
    const r = 7;
    const cx = Math.max(r + 6, Math.min(vp.w - r - 6, cssX + 18));
    const cy = Math.max(r + 6, Math.min(vp.h - r - 6, cssY + 18));
    const clamped = Math.max(0.02, Math.min(1, progress));

    ctx.save();
    // Frosted dark disc backing for clear contrast over both light and dark wallpapers
    ctx.fillStyle = 'rgba(15, 23, 42, 0.62)';
    ctx.beginPath();
    ctx.arc(cx, cy, r + 2.5, 0, Math.PI * 2);
    ctx.fill();

    // Subtle track ring
    ctx.strokeStyle = 'rgba(226, 238, 255, 0.24)';
    ctx.lineWidth = 1.8;
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, Math.PI * 2);
    ctx.stroke();

    // Electric-blue glowing progress arc sweeping from 12 o'clock
    const startAngle = -Math.PI / 2;
    const endAngle = startAngle + clamped * Math.PI * 2;
    ctx.strokeStyle = 'rgba(175, 232, 255, 0.96)';
    ctx.shadowColor = 'rgba(0, 140, 255, 0.95)';
    ctx.shadowBlur = 7;
    ctx.lineWidth = 2.1;
    ctx.lineCap = 'round';
    ctx.beginPath();
    ctx.arc(cx, cy, r, startAngle, endAngle);
    ctx.stroke();
    ctx.restore();
  }

  function drawRestrainedLightTrail(now) {
    const cutoff = now - TRAIL_TTL_MS;
    while (state.trail.length > 0 && state.trail[0].ts < cutoff) {
      state.trail.shift();
    }
    if (state.trail.length < 2 || state.liveStroke.length > 0 || state.liveDrag) return;

    ctx.save();
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.shadowColor = 'rgba(0, 136, 255, 0.72)';
    ctx.shadowBlur = 6;

    for (let i = 1; i < state.trail.length; i += 1) {
      const a = toCssPt(state.trail[i - 1].x, state.trail[i - 1].y);
      const b = toCssPt(state.trail[i].x, state.trail[i].y);
      const life = Math.max(0, Math.min(1, (state.trail[i].ts - cutoff) / TRAIL_TTL_MS));
      const eased = life * life;
      ctx.strokeStyle = `rgba(110, 210, 255, ${(eased * 0.42).toFixed(3)})`;
      ctx.lineWidth = 0.6 + eased * 1.9;
      ctx.beginPath();
      ctx.moveTo(a.x, a.y);
      ctx.lineTo(b.x, b.y);
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawHighlightFrame(r, label, isBackground, cursorPt) {
    const vp = getLogicalViewport();
    // Inset slightly if the frame hugs screen edges (e.g. desktop / maximized window)
    const inset = isBackground ? 3 : 0;
    const fx = Math.max(inset, r.x);
    const fy = Math.max(inset, r.y);
    const fw = Math.min(vp.w - inset, r.x + r.w) - fx;
    const fh = Math.min(vp.h - inset, r.y + r.h) - fy;
    if (fw <= 2 || fh <= 2) return;

    ctx.save();
    ctx.fillStyle = isBackground ? 'rgba(56, 189, 248, 0.032)' : 'rgba(56, 189, 248, 0.05)';
    ctx.strokeStyle = 'rgba(235, 248, 255, 0.94)';
    ctx.lineWidth = isBackground ? 2.0 : 1.6;
    ctx.shadowColor = 'rgba(0, 136, 255, 0.88)';
    ctx.shadowBlur = isBackground ? 14 : 12;
    ctx.beginPath();
    ctx.roundRect(fx, fy, fw, fh, isBackground ? 10 : 6);
    ctx.fill();
    ctx.stroke();
    ctx.restore();

    if (label) {
      if (isBackground && fw > 460 && fh > 320 && cursorPt) {
        const c = toCssPt(cursorPt.x, cursorPt.y);
        drawRoundedTag(c.x + 18, c.y + 18, label, true);
      } else {
        const tagY = fy + fh + 8 + 24 > vp.h ? fy - 30 : fy + fh + 8;
        drawRoundedTag(fx, tagY, label, true);
      }
    }
  }

  function drawNodeCheckmark(targetCtx, cx, cy, accentColor) {
    targetCtx.save();
    targetCtx.shadowBlur = 0;
    targetCtx.fillStyle = accentColor || '#0084ff';
    targetCtx.beginPath();
    targetCtx.arc(cx, cy, 6, 0, Math.PI * 2);
    targetCtx.fill();
    targetCtx.strokeStyle = '#ffffff';
    targetCtx.lineWidth = 1.6;
    targetCtx.lineCap = 'round';
    targetCtx.lineJoin = 'round';
    targetCtx.beginPath();
    targetCtx.moveTo(cx - 2.8, cy + 0.1);
    targetCtx.lineTo(cx - 0.7, cy + 2.2);
    targetCtx.lineTo(cx + 3.0, cy - 2.1);
    targetCtx.stroke();
    targetCtx.restore();
  }

  function drawCapturedGeometry(targetCtx, geom, opts) {
    if (!hasValidGeometry(geom)) {
      return { drawn: false, shape: null, badgeAnchor: null, tagAnchor: null, bounds: null };
    }
    const mapPt = opts.mapPt;
    const mapRect = opts.mapRect;
    const coordScale =
      typeof opts.coordScale === 'number' && Number.isFinite(opts.coordScale) && opts.coordScale > 0
        ? opts.coordScale
        : 1;
    const isBackground = Boolean(opts.isBackground);
    const isPicked = Boolean(opts.isPicked);
    const vp = opts.vp || null;
    const accentColor = opts.accentColor || '#0084ff';
    const strokeStyle =
      opts.strokeStyle || (isPicked ? '#38bdf8' : 'rgba(235, 248, 255, 0.94)');
    const glowColor = opts.glowColor || 'rgba(0, 136, 255, 0.88)';
    const fillStyle =
      opts.fillStyle ||
      (isBackground
        ? 'rgba(56, 189, 248, 0.032)'
        : isPicked
          ? 'rgba(56, 189, 248, 0.08)'
          : 'rgba(56, 189, 248, 0.05)');
    const lineWidth =
      typeof opts.lineWidth === 'number' ? opts.lineWidth : isBackground ? 2.0 : isPicked ? 1.8 : 1.6;

    if (geom.shape === 'rect') {
      const r = mapRect(geom.rect);
      if (!r) return { drawn: false, shape: 'rect', badgeAnchor: null, tagAnchor: null, bounds: null };
      const inset = isBackground ? 3 : 0;
      const fx = vp ? Math.max(inset, r.x) : r.x;
      const fy = vp ? Math.max(inset, r.y) : r.y;
      const fw = vp ? Math.min(vp.w - inset, r.x + r.w) - fx : r.w;
      const fh = vp ? Math.min(vp.h - inset, r.y + r.h) - fy : r.h;
      if (fw <= 2 || fh <= 2) {
        return { drawn: false, shape: 'rect', badgeAnchor: null, tagAnchor: null, bounds: null };
      }
      targetCtx.save();
      targetCtx.fillStyle = fillStyle;
      targetCtx.strokeStyle = strokeStyle;
      targetCtx.lineWidth = lineWidth;
      targetCtx.shadowColor = glowColor;
      targetCtx.shadowBlur = isBackground ? 14 : 12;
      targetCtx.beginPath();
      targetCtx.roundRect(fx, fy, fw, fh, isBackground ? 10 : 6);
      targetCtx.fill();
      targetCtx.stroke();
      targetCtx.restore();
      return {
        drawn: true,
        shape: 'rect',
        badgeAnchor: { x: fx + fw + 8, y: fy - 6 },
        tagAnchor: { x: fx, y: fy + fh + 8 },
        bounds: { x: fx, y: fy, w: fw, h: fh },
      };
    }

    if (geom.shape === 'rotated_rect') {
      const c = mapPt(geom.cx, geom.cy);
      const rw = geom.w / coordScale;
      const rh = geom.h / coordScale;
      if (rw <= 2 || rh <= 2) {
        return {
          drawn: false,
          shape: 'rotated_rect',
          badgeAnchor: null,
          tagAnchor: null,
          bounds: null,
        };
      }
      const rad = (geom.angle_deg * Math.PI) / 180;
      const cos = Math.cos(rad);
      const sin = Math.sin(rad);
      const hw = rw * 0.5;
      const hh = rh * 0.5;
      const localCorners = [
        [-hw, -hh],
        [hw, -hh],
        [hw, hh],
        [-hw, hh],
      ];
      const corners = localCorners.map(([lx, ly]) => ({
        x: c.x + lx * cos - ly * sin,
        y: c.y + lx * sin + ly * cos,
      }));
      let minX = corners[0].x;
      let maxX = corners[0].x;
      let minY = corners[0].y;
      let maxY = corners[0].y;
      let badgeCorner = corners[0];
      let bestScore = corners[0].x - corners[0].y;
      for (let i = 1; i < corners.length; i += 1) {
        const p = corners[i];
        if (p.x < minX) minX = p.x;
        if (p.x > maxX) maxX = p.x;
        if (p.y < minY) minY = p.y;
        if (p.y > maxY) maxY = p.y;
        const score = p.x - p.y;
        if (score > bestScore) {
          bestScore = score;
          badgeCorner = p;
        }
      }

      targetCtx.save();
      targetCtx.fillStyle = fillStyle;
      targetCtx.strokeStyle = strokeStyle;
      targetCtx.shadowColor = glowColor;
      targetCtx.shadowBlur = 12;
      targetCtx.lineWidth = lineWidth;
      targetCtx.lineJoin = 'round';
      targetCtx.beginPath();
      targetCtx.moveTo(corners[0].x, corners[0].y);
      targetCtx.lineTo(corners[1].x, corners[1].y);
      targetCtx.lineTo(corners[2].x, corners[2].y);
      targetCtx.lineTo(corners[3].x, corners[3].y);
      targetCtx.closePath();
      targetCtx.fill();
      targetCtx.stroke();
      targetCtx.restore();

      return {
        drawn: true,
        shape: 'rotated_rect',
        badgeAnchor: { x: badgeCorner.x + 10, y: badgeCorner.y - 8 },
        tagAnchor: { x: minX, y: maxY + 8 },
        bounds: { x: minX, y: minY, w: maxX - minX, h: maxY - minY },
      };
    }

    if (geom.shape === 'polyline') {
      const pts = [];
      for (const rawPt of geom.points) {
        const p = readGeomPoint(rawPt);
        if (p) pts.push(mapPt(p.x, p.y));
      }
      if (pts.length === 0) {
        return {
          drawn: false,
          shape: 'polyline',
          badgeAnchor: null,
          tagAnchor: null,
          bounds: null,
        };
      }
      if (pts.length === 1) {
        const p0 = pts[0];
        targetCtx.save();
        targetCtx.fillStyle = '#38bdf8';
        targetCtx.shadowColor = glowColor;
        targetCtx.shadowBlur = 10;
        targetCtx.beginPath();
        targetCtx.arc(p0.x, p0.y, 4, 0, Math.PI * 2);
        targetCtx.fill();
        targetCtx.restore();
        return {
          drawn: true,
          shape: 'polyline',
          badgeAnchor: { x: p0.x + 12, y: p0.y - 12 },
          tagAnchor: { x: p0.x + 12, y: p0.y + 10 },
          bounds: { x: p0.x, y: p0.y, w: 0, h: 0 },
        };
      }
      let minX = pts[0].x;
      let maxX = pts[0].x;
      let minY = pts[0].y;
      let maxY = pts[0].y;
      for (let i = 1; i < pts.length; i += 1) {
        if (pts[i].x < minX) minX = pts[i].x;
        if (pts[i].x > maxX) maxX = pts[i].x;
        if (pts[i].y < minY) minY = pts[i].y;
        if (pts[i].y > maxY) maxY = pts[i].y;
      }

      targetCtx.save();
      targetCtx.beginPath();
      targetCtx.moveTo(pts[0].x, pts[0].y);
      for (let i = 1; i < pts.length; i += 1) {
        targetCtx.lineTo(pts[i].x, pts[i].y);
      }
      if (geom.closed && pts.length >= 3) {
        targetCtx.closePath();
        targetCtx.fillStyle = isPicked ? 'rgba(56, 189, 248, 0.09)' : 'rgba(56, 189, 248, 0.06)';
        targetCtx.fill();
      }
      targetCtx.strokeStyle = isPicked ? '#38bdf8' : 'rgba(56, 189, 248, 0.94)';
      targetCtx.shadowColor = glowColor;
      targetCtx.shadowBlur = 10;
      targetCtx.lineWidth = Math.max(2.2, lineWidth);
      targetCtx.lineCap = 'round';
      targetCtx.lineJoin = 'round';
      targetCtx.stroke();

      targetCtx.shadowBlur = 0;
      targetCtx.strokeStyle = 'rgba(235, 248, 255, 0.92)';
      targetCtx.lineWidth = 1.1;
      targetCtx.stroke();
      targetCtx.restore();

      return {
        drawn: true,
        shape: 'polyline',
        badgeAnchor: { x: pts[0].x + 12, y: pts[0].y - 12 },
        tagAnchor: { x: minX, y: maxY + 8 },
        bounds: { x: minX, y: minY, w: maxX - minX, h: maxY - minY },
      };
    }

    if (geom.shape === 'edge_chain_3d') {
      const mappedChains = [];
      if (Array.isArray(geom.chains)) {
        for (const rawChain of geom.chains) {
          if (!Array.isArray(rawChain)) continue;
          const chainPts = [];
          for (const rawPt of rawChain) {
            const p = readGeomPoint(rawPt);
            if (p) chainPts.push(mapPt(p.x, p.y));
          }
          if (chainPts.length >= 2) {
            mappedChains.push(chainPts);
          }
        }
      }
      const rawAnchor = readGeomPoint(geom.anchor);
      const mappedAnchor = rawAnchor ? mapPt(rawAnchor.x, rawAnchor.y) : null;

      if (mappedChains.length > 0) {
        let minX = mappedChains[0][0].x;
        let maxX = mappedChains[0][0].x;
        let minY = mappedChains[0][0].y;
        let maxY = mappedChains[0][0].y;
        for (const ch of mappedChains) {
          for (const p of ch) {
            if (p.x < minX) minX = p.x;
            if (p.x > maxX) maxX = p.x;
            if (p.y < minY) minY = p.y;
            if (p.y > maxY) maxY = p.y;
          }
        }

        const traceChains = () => {
          targetCtx.beginPath();
          for (const ch of mappedChains) {
            targetCtx.moveTo(ch[0].x, ch[0].y);
            for (let i = 1; i < ch.length; i += 1) {
              targetCtx.lineTo(ch[i].x, ch[i].y);
            }
          }
        };

        // Layer 1: Wide outer electric-blue Gaussian glow halo (STRICTLY zero 2D bounding box)
        targetCtx.save();
        targetCtx.strokeStyle = 'rgba(0, 140, 255, 0.45)';
        targetCtx.shadowColor = 'rgba(0, 136, 255, 0.95)';
        targetCtx.shadowBlur = 18;
        targetCtx.lineWidth = 5.5;
        targetCtx.lineCap = 'round';
        targetCtx.lineJoin = 'round';
        traceChains();
        targetCtx.stroke();
        targetCtx.restore();

        // Layer 2: Tight inner neon cyan-blue Gaussian glow + bright core filament
        targetCtx.save();
        targetCtx.strokeStyle = 'rgba(56, 189, 248, 0.94)';
        targetCtx.shadowColor = 'rgba(56, 189, 248, 0.96)';
        targetCtx.shadowBlur = 8;
        targetCtx.lineWidth = 2.6;
        targetCtx.lineCap = 'round';
        targetCtx.lineJoin = 'round';
        traceChains();
        targetCtx.stroke();

        targetCtx.shadowBlur = 0;
        targetCtx.strokeStyle = 'rgba(224, 248, 255, 0.98)';
        targetCtx.lineWidth = 1.2;
        traceChains();
        targetCtx.stroke();
        targetCtx.restore();

        const firstChain = mappedChains[0];
        const effectiveAnchor = mappedAnchor || firstChain[Math.floor(firstChain.length / 2)];
        return {
          drawn: true,
          shape: 'edge_chain_3d',
          badgeAnchor: { x: effectiveAnchor.x + 14, y: effectiveAnchor.y - 12 },
          tagAnchor: { x: effectiveAnchor.x + 14, y: effectiveAnchor.y + 12 },
          bounds: { x: minX, y: minY, w: maxX - minX, h: maxY - minY },
        };
      }

      if (mappedAnchor) {
        // Lightweight point-anchor badge dot when no 3D edge point list is present (ZERO 32x32 2D box)
        targetCtx.save();
        targetCtx.fillStyle = 'rgba(0, 140, 255, 0.28)';
        targetCtx.strokeStyle = 'rgba(56, 189, 248, 0.88)';
        targetCtx.shadowColor = 'rgba(0, 136, 255, 0.95)';
        targetCtx.shadowBlur = 12;
        targetCtx.lineWidth = 1.5;
        targetCtx.beginPath();
        targetCtx.arc(mappedAnchor.x, mappedAnchor.y, 5.5, 0, Math.PI * 2);
        targetCtx.fill();
        targetCtx.stroke();

        targetCtx.shadowBlur = 0;
        targetCtx.fillStyle = 'rgba(224, 248, 255, 0.98)';
        targetCtx.beginPath();
        targetCtx.arc(mappedAnchor.x, mappedAnchor.y, 2.2, 0, Math.PI * 2);
        targetCtx.fill();
        targetCtx.restore();

        return {
          drawn: true,
          shape: 'edge_chain_3d',
          badgeAnchor: { x: mappedAnchor.x + 14, y: mappedAnchor.y - 12 },
          tagAnchor: { x: mappedAnchor.x + 14, y: mappedAnchor.y + 12 },
          bounds: { x: mappedAnchor.x, y: mappedAnchor.y, w: 0, h: 0 },
        };
      }

      return {
        drawn: false,
        shape: 'edge_chain_3d',
        badgeAnchor: null,
        tagAnchor: null,
        bounds: null,
      };
    }

    if (geom.shape === 'multi_node') {
      const mappedNodes = [];
      for (const rawNode of geom.nodes) {
        if (!isValidScreenRect(rawNode)) continue;
        const nr = mapRect(rawNode);
        if (nr && nr.w > 2 && nr.h > 2) {
          mappedNodes.push(nr);
        }
      }
      if (mappedNodes.length === 0) {
        return {
          drawn: false,
          shape: 'multi_node',
          badgeAnchor: null,
          tagAnchor: null,
          bounds: null,
        };
      }

      let minX = mappedNodes[0].x;
      let minY = mappedNodes[0].y;
      let maxX = mappedNodes[0].x + mappedNodes[0].w;
      let maxY = mappedNodes[0].y + mappedNodes[0].h;

      // Render each node's individual contour + checkmark badge (ZERO outer union bounding box)
      targetCtx.save();
      targetCtx.fillStyle = isPicked ? 'rgba(56, 189, 248, 0.11)' : 'rgba(56, 189, 248, 0.08)';
      targetCtx.strokeStyle = isPicked ? 'rgba(125, 211, 252, 0.94)' : strokeStyle;
      targetCtx.shadowColor = glowColor;
      targetCtx.shadowBlur = 9;
      targetCtx.lineWidth = Math.max(1.6, lineWidth);
      for (const nr of mappedNodes) {
        if (nr.x < minX) minX = nr.x;
        if (nr.y < minY) minY = nr.y;
        if (nr.x + nr.w > maxX) maxX = nr.x + nr.w;
        if (nr.y + nr.h > maxY) maxY = nr.y + nr.h;
        targetCtx.beginPath();
        targetCtx.roundRect(nr.x, nr.y, nr.w, nr.h, 6);
        targetCtx.fill();
        targetCtx.stroke();
      }
      targetCtx.restore();

      for (const nr of mappedNodes) {
        if (nr.w >= 16 && nr.h >= 16) {
          drawNodeCheckmark(targetCtx, nr.x + nr.w - 8, nr.y + 8, accentColor);
        }
      }

      const first = mappedNodes[0];
      return {
        drawn: true,
        shape: 'multi_node',
        badgeAnchor: { x: first.x + first.w + 8, y: first.y - 6 },
        tagAnchor: { x: minX, y: maxY + 8 },
        bounds: { x: minX, y: minY, w: maxX - minX, h: maxY - minY },
      };
    }

    return { drawn: false, shape: null, badgeAnchor: null, tagAnchor: null, bounds: null };
  }

  function drawHoverGeometry(geom, label, isBackground, cursorPt) {
    const vp = getLogicalViewport();
    const res = drawCapturedGeometry(ctx, geom, {
      mapPt: toCssPt,
      mapRect: toCssRect,
      coordScale: getEffectiveScale(),
      isBackground,
      isPicked: false,
      accentColor: '#0084ff',
      vp,
    });
    if (!res.drawn) return false;

    if (label) {
      if (
        isBackground &&
        res.bounds &&
        res.bounds.w > 460 &&
        res.bounds.h > 320 &&
        cursorPt
      ) {
        const c = toCssPt(cursorPt.x, cursorPt.y);
        drawRoundedTag(c.x + 18, c.y + 18, label, true);
      } else if (res.tagAnchor) {
        const topY = res.bounds ? res.bounds.y : res.tagAnchor.y;
        const tagY = res.tagAnchor.y + 24 > vp.h ? topY - 30 : res.tagAnchor.y;
        drawRoundedTag(res.tagAnchor.x, tagY, label, true);
      }
    }
    return true;
  }

  function redraw(now = performance.now()) {
    if (!canvas || !ctx) return;
    syncCanvasSize();
    const vp = getLogicalViewport();
    ctx.clearRect(0, 0, vp.w, vp.h);
    if (!state.active) return;

    // -1. Frozen transient popup/menu backdrop (P1-3)
    if (state.frozenBackdrop && state.frozenBackdrop.loaded && state.frozenBackdrop.img) {
      const fb = state.frozenBackdrop;
      const topLeft = toCssPt(fb.originX, fb.originY);
      const cssW = fb.w / getEffectiveScale();
      const cssH = fb.h / getEffectiveScale();
      ctx.save();
      try {
        ctx.drawImage(fb.img, topLeft.x, topLeft.y, cssW, cssH);
      } catch (_err) {}
      ctx.restore();
      drawCompactSemanticTag(Math.round(vp.w / 2), 20, '已冻结瞬态弹窗', '#0284c7');
    }

    // 0. Green-Brush Deep Scan Inspection View (yellow water + emerged crystal-clear blue buttons)
    drawScanInspectionLayer(now);

    // 1. Picked items during current selection session
    const placedBadges = [];
    for (const item of state.pickedItems) {
      if (!isPickedItemVisibleForOwner(item, state.activeOwnerHwnd)) {
        continue;
      }
      if (hasValidGeometry(item.geometry)) {
        const isRed = item.color === 'red';
        const isExcel = item.mode === 'excel_box' || item.mode === 'excel_cell';
        const accentColor = isRed ? '#ef4444' : isExcel ? '#10b981' : '#0084ff';
        const strokeStyle = isRed ? '#ef4444' : isExcel ? '#10b981' : '#38bdf8';
        const glowColor = isRed
          ? 'rgba(239, 68, 68, 0.58)'
          : isExcel
            ? 'rgba(16, 185, 129, 0.72)'
            : 'rgba(0, 136, 255, 0.85)';
        const fillStyle = isRed
          ? 'rgba(239, 68, 68, 0.08)'
          : isExcel
            ? 'rgba(16, 185, 129, 0.10)'
            : 'rgba(56, 189, 248, 0.08)';
        const res = drawCapturedGeometry(ctx, item.geometry, {
          mapPt: toCssPt,
          mapRect: toCssRect,
          coordScale: getEffectiveScale(),
          isBackground: false,
          isPicked: true,
          accentColor,
          strokeStyle,
          glowColor,
          fillStyle,
          lineWidth: 1.8,
          vp,
        });
        if (res.drawn) {
          if (item.n) {
            let pos = null;
            if (item.geometry.shape === 'rect' && item.geometry.rect) {
              pos = chooseOptimalBadgePos(toCssRect(item.geometry.rect), vp.w, vp.h, 11, placedBadges);
            } else if (res.badgeAnchor) {
              pos = {
                x: Math.max(14, Math.min(vp.w - 14, res.badgeAnchor.x)),
                y: Math.max(14, Math.min(vp.h - 14, res.badgeAnchor.y)),
              };
            }
            if (pos) {
              drawNumberBadge(pos.x, pos.y, item.n, accentColor);
              placedBadges.push(pos);
            }
          }
          continue;
        }
      }

      const isBlueStroke =
        item.color === 'blue' ||
        item.mode === 'blue_lasso' ||
        item.mode === 'blue_box' ||
        item.mode === 'blue_text';

      if (isBlueStroke) {
        // Highlight every selected foreground element in the group with crisp blue frames + Auto-SoM micro badges
        if (Array.isArray(item.itemRects) && item.itemRects.length > 0) {
          ctx.save();
          ctx.fillStyle = 'rgba(56, 189, 248, 0.11)';
          ctx.strokeStyle = 'rgba(125, 211, 252, 0.92)';
          ctx.shadowColor = 'rgba(0, 136, 255, 0.72)';
          ctx.shadowBlur = 8;
          ctx.lineWidth = 1.6;
          const mappedGroupItems = [];
          for (const rawIr of item.itemRects) {
            const ir = toCssRect(rawIr);
            if (!ir || ir.w <= 2 || ir.h <= 2) continue;
            mappedGroupItems.push(ir);
            ctx.beginPath();
            ctx.roundRect(ir.x, ir.y, ir.w, ir.h, 5);
            ctx.fill();
            ctx.stroke();
          }
          ctx.restore();

          if (mappedGroupItems.length >= 2) {
            const somPlaced = placedBadges.slice();
            const somLimit = Math.min(24, mappedGroupItems.length);
            for (let idx = 0; idx < somLimit; idx += 1) {
              const ir = mappedGroupItems[idx];
              if (ir.w <= 8 || ir.h <= 8) continue;
              const pos = chooseOptimalBadgePos(ir, vp.w, vp.h, 8, somPlaced);
              drawMicroSomBadge(pos.x, pos.y, idx + 1, '#0284c7');
              somPlaced.push(pos);
            }
          }
        }

        if (item.mode === 'blue_lasso' && item.strokes && item.strokes.length > 1) {
          ctx.save();
          ctx.strokeStyle = '#38bdf8';
          ctx.shadowColor = 'rgba(0, 136, 255, 0.78)';
          ctx.shadowBlur = 9;
          ctx.lineWidth = 2.4;
          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';
          ctx.beginPath();
          const p0 = toCssPt(item.strokes[0].x, item.strokes[0].y);
          ctx.moveTo(p0.x, p0.y);
          for (let i = 1; i < item.strokes.length; i += 1) {
            const p = toCssPt(item.strokes[i].x, item.strokes[i].y);
            ctx.lineTo(p.x, p.y);
          }
          ctx.stroke();
          ctx.restore();
          const bx = Math.max(14, Math.min(vp.w - 14, p0.x + 12));
          const by = Math.max(14, Math.min(vp.h - 14, p0.y - 12));
          drawNumberBadge(bx, by, item.n, '#0084ff');
          placedBadges.push({ x: bx, y: by });
        } else if (item.rect) {
          const r = toCssRect(item.rect);
          ctx.save();
          ctx.fillStyle = 'rgba(56, 189, 248, 0.08)';
          ctx.strokeStyle = '#38bdf8';
          ctx.shadowColor = 'rgba(0, 136, 255, 0.78)';
          ctx.shadowBlur = 10;
          ctx.lineWidth = 1.8;
          ctx.beginPath();
          ctx.roundRect(r.x, r.y, Math.max(4, r.w), Math.max(4, r.h), 6);
          ctx.fill();
          ctx.stroke();
          ctx.restore();
          const bpos = chooseOptimalBadgePos(r, vp.w, vp.h, 11, placedBadges);
          drawNumberBadge(bpos.x, bpos.y, item.n, '#0084ff');
          placedBadges.push(bpos);
        }
      } else if (item.strokes && item.strokes.length > 1) {
        ctx.save();
        ctx.strokeStyle = '#ef4444';
        ctx.shadowColor = 'rgba(239, 68, 68, 0.55)';
        ctx.shadowBlur = 8;
        ctx.lineWidth = 2.6;
        ctx.lineCap = 'round';
        ctx.lineJoin = 'round';
        ctx.beginPath();
        const p0 = toCssPt(item.strokes[0].x, item.strokes[0].y);
        ctx.moveTo(p0.x, p0.y);
        for (let i = 1; i < item.strokes.length; i += 1) {
          const p = toCssPt(item.strokes[i].x, item.strokes[i].y);
          ctx.lineTo(p.x, p.y);
        }
        ctx.stroke();
        ctx.restore();
        const bx = Math.max(14, Math.min(vp.w - 14, p0.x + 12));
        const by = Math.max(14, Math.min(vp.h - 14, p0.y - 12));
        drawNumberBadge(bx, by, item.n, '#ef4444');
        placedBadges.push({ x: bx, y: by });
      } else if (item.rect) {
        const r = toCssRect(item.rect);
        const fx = Math.max(3, r.x);
        const fy = Math.max(3, r.y);
        const fw = Math.min(vp.w - 3, r.x + r.w) - fx;
        const fh = Math.min(vp.h - 3, r.y + r.h) - fy;
        if (fw <= 2 || fh <= 2) continue;
        const isExcel = item.mode === 'excel_box' || item.mode === 'excel_cell';
        const isWord = item.mode === 'word_text';
        const strokeColor = isExcel ? '#10b981' : isWord ? '#38bdf8' : '#ffffff';
        const glowColor = isExcel
          ? 'rgba(16, 185, 129, 0.72)'
          : isWord
          ? 'rgba(56, 189, 248, 0.72)'
          : 'rgba(0, 140, 255, 0.85)';
        const badgeColor = isExcel ? '#10b981' : isWord ? '#0284c7' : '#0084ff';
        ctx.save();
        if (isExcel) {
          ctx.fillStyle = 'rgba(16, 185, 129, 0.10)';
        } else if (isWord) {
          ctx.fillStyle = 'rgba(56, 189, 248, 0.12)';
        }
        ctx.strokeStyle = strokeColor;
        ctx.shadowColor = glowColor;
        ctx.shadowBlur = 12;
        ctx.lineWidth = isExcel ? 2.0 : 1.8;
        ctx.beginPath();
        ctx.roundRect(fx, fy, fw, fh, isExcel ? 3 : 6);
        if (isExcel || isWord) ctx.fill();
        ctx.stroke();
        ctx.restore();
        const bpos = chooseOptimalBadgePos({ x: fx, y: fy, w: fw, h: fh }, vp.w, vp.h, 11, placedBadges);
        drawNumberBadge(bpos.x, bpos.y, item.n, badgeColor);
        placedBadges.push(bpos);
      }
    }

    // 2. Hover feedback: immediate conforming geometry / blue box for foreground elements; 1s dwell ring -> blue box for backgrounds/desktop
    if (state.liveStroke.length === 0 && !state.liveDrag && state.hover) {
      const kind = state.hover.kind || (state.hover.ok ? 'element' : 'none');
      const curPt = state.cursor || state.hover.cursor;
      const hoverHasGeom = hasValidGeometry(state.hover.geometry);
      if (kind === 'element' && (hoverHasGeom || state.hover.rect)) {
        const hoverLabel =
          typeof state.hover.label === 'string'
            ? state.hover.label
            : hoverHasGeom && state.hover.geometry.shape === 'edge_chain_3d'
              ? ''
              : '可抓取元素';
        const drawnGeom = hoverHasGeom
          ? drawHoverGeometry(state.hover.geometry, hoverLabel, false, curPt)
          : false;
        if (!drawnGeom && state.hover.rect) {
          drawHighlightFrame(
            toCssRect(state.hover.rect),
            state.hover.label || '可抓取元素',
            false,
            curPt
          );
        }
      } else if (kind === 'background' && (hoverHasGeom || state.hover.rect) && state.dwell) {
        const durationMs = resolveDwellDurationMs(state.dwell.durationMs, BG_DWELL_MS);
        const elapsed = Math.max(0, now - state.dwell.startTs);
        if (!state.dwell.unlocked && elapsed >= durationMs) {
          state.dwell.unlocked = true;
        }
        const ringShowAfter = Math.min(BG_RING_SHOW_AFTER_MS, durationMs * 0.5);
        if (state.dwell.unlocked) {
          const drawnGeom = hoverHasGeom
            ? drawHoverGeometry(state.hover.geometry, state.hover.label || '背景', true, curPt)
            : false;
          if (!drawnGeom && state.hover.rect) {
            drawHighlightFrame(
              toCssRect(state.hover.rect),
              state.hover.label || '背景',
              true,
              curPt
            );
          }
        } else if (elapsed >= ringShowAfter && curPt) {
          const c = toCssPt(curPt.x, curPt.y);
          const progress = (elapsed - ringShowAfter) / Math.max(1, durationMs - ringShowAfter);
          drawDwellProgressRing(c.x, c.y, progress);
        }
      }
    }

    // 3. Live drag feedback:
    //    - word_text: subtle sky-blue text-selection band (NO red line)
    //    - excel_box: crisp emerald rectangular cell marquee (NO red line)
    //    - stroke (default + PPT): classic red freehand line
    if (state.liveDrag && state.liveDrag.start && state.liveDrag.end) {
      const a = toCssPt(state.liveDrag.start.x, state.liveDrag.start.y);
      const b = toCssPt(state.liveDrag.end.x, state.liveDrag.end.y);
      const rx = Math.min(a.x, b.x);
      const ry = Math.min(a.y, b.y);
      const rw = Math.max(4, Math.abs(b.x - a.x));
      const rh = Math.max(16, Math.abs(b.y - a.y));

      ctx.save();
      if (state.liveDrag.mode === 'excel_box') {
        ctx.fillStyle = 'rgba(16, 185, 129, 0.12)';
        ctx.strokeStyle = '#10b981';
        ctx.shadowColor = 'rgba(16, 185, 129, 0.55)';
        ctx.shadowBlur = 10;
        ctx.lineWidth = 2.0;
        ctx.beginPath();
        ctx.roundRect(rx, ry, rw, rh, 3);
        ctx.fill();
        ctx.stroke();
        ctx.restore();
        drawRoundedTag(b.x + 14, b.y + 14, '框选单元格', true);
      } else if (state.liveDrag.mode === 'word_text') {
        ctx.fillStyle = 'rgba(56, 189, 248, 0.13)';
        ctx.strokeStyle = 'rgba(56, 189, 248, 0.65)';
        ctx.setLineDash([4, 3]);
        ctx.lineWidth = 1.2;
        ctx.beginPath();
        ctx.roundRect(rx, ry, rw, rh, 3);
        ctx.fill();
        ctx.stroke();
        ctx.restore();
        drawRoundedTag(b.x + 14, b.y + 14, '光标选字', true);
      } else {
        ctx.restore();
      }
    } else if (state.liveStroke.length > 1) {
      if (state.liveStrokeColor === 'red') {
        // Right-button RED freehand doodle (produces annotated + clean dual screenshot capsule)
        ctx.save();
        ctx.strokeStyle = '#ef4444';
        ctx.shadowColor = 'rgba(239, 68, 68, 0.65)';
        ctx.shadowBlur = 8;
        ctx.lineWidth = 2.8;
        ctx.lineCap = 'round';
        ctx.lineJoin = 'round';
        ctx.beginPath();
        const first = toCssPt(state.liveStroke[0].x, state.liveStroke[0].y);
        ctx.moveTo(first.x, first.y);
        for (let i = 1; i < state.liveStroke.length; i += 1) {
          const pt = toCssPt(state.liveStroke[i].x, state.liveStroke[i].y);
          ctx.lineTo(pt.x, pt.y);
        }
        ctx.stroke();
        ctx.restore();
        const last = toCssPt(
          state.liveStroke[state.liveStroke.length - 1].x,
          state.liveStroke[state.liveStroke.length - 1].y,
        );
        drawRoundedTag(last.x + 14, last.y + 14, '红线涂鸦截图', false);
      } else {
        // Left-button BLUE drag: strictly obeys backend `gestureMode` ("box" | "lasso"),
        // falling back to local `classifyBlueGesture` only when `gestureMode` is absent.
        const first = toCssPt(state.liveStroke[0].x, state.liveStroke[0].y);
        const last = toCssPt(
          state.liveStroke[state.liveStroke.length - 1].x,
          state.liveStroke[state.liveStroke.length - 1].y,
        );
        if (state.blueGesture.mode !== 'lasso') {
          const rx = Math.min(first.x, last.x);
          const ry = Math.min(first.y, last.y);
          const rw = Math.max(4, Math.abs(last.x - first.x));
          const rh = Math.max(4, Math.abs(last.y - first.y));
          state.blueGesture.lastBox = { x: rx, y: ry, w: rw, h: rh };

          ctx.save();
          ctx.fillStyle = 'rgba(56, 189, 248, 0.10)';
          ctx.strokeStyle = '#38bdf8';
          ctx.shadowColor = 'rgba(0, 136, 255, 0.72)';
          ctx.shadowBlur = 10;
          ctx.lineWidth = 1.8;
          ctx.beginPath();
          ctx.roundRect(rx, ry, rw, rh, 5);
          ctx.fill();
          ctx.stroke();
          ctx.restore();
          drawRoundedTag(last.x + 14, last.y + 14, '蓝线框选 / 划字', true);
        } else {
          const MORPH_MS = 160;
          const t =
            state.blueGesture.morphStartTs > 0
              ? Math.max(0, Math.min(1, (now - state.blueGesture.morphStartTs) / MORPH_MS))
              : 1;
          const eased = 1 - Math.pow(1 - t, 3);

          // 1) Fade out the previous blue selection box seamlessly during the first 160ms
          if (t < 1 && state.blueGesture.lastBox) {
            const lb = state.blueGesture.lastBox;
            const expand = eased * 4;
            ctx.save();
            ctx.globalAlpha = 1 - eased;
            ctx.fillStyle = 'rgba(56, 189, 248, 0.09)';
            ctx.strokeStyle = '#38bdf8';
            ctx.setLineDash([5, 4]);
            ctx.lineWidth = 1.5;
            ctx.beginPath();
            ctx.roundRect(lb.x - expand, lb.y - expand, lb.w + expand * 2, lb.h + expand * 2, 8);
            ctx.fill();
            ctx.stroke();
            ctx.restore();
          }

          // 2) Bloom in the glowing blue freehand lasso with soft translucent enclosed fill
          ctx.save();
          ctx.globalAlpha = Math.max(0.3, eased);
          ctx.beginPath();
          ctx.moveTo(first.x, first.y);
          for (let i = 1; i < state.liveStroke.length; i += 1) {
            const pt = toCssPt(state.liveStroke[i].x, state.liveStroke[i].y);
            ctx.lineTo(pt.x, pt.y);
          }
          if (state.liveStroke.length >= 6) {
            ctx.save();
            ctx.closePath();
            ctx.fillStyle = 'rgba(56, 189, 248, 0.085)';
            ctx.fill();
            ctx.restore();
          }
          ctx.strokeStyle = '#38bdf8';
          ctx.shadowColor = 'rgba(0, 136, 255, 0.85)';
          ctx.shadowBlur = 9;
          ctx.lineWidth = 2.6 + (1 - eased) * 1.1;
          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';
          ctx.stroke();

          // Subtle dashed closing chord so the user sees the enclosed lasso region
          if (state.liveStroke.length >= 6) {
            ctx.shadowBlur = 0;
            ctx.strokeStyle = 'rgba(125, 211, 252, 0.42)';
            ctx.lineWidth = 1.2;
            ctx.setLineDash([4, 4]);
            ctx.beginPath();
            ctx.moveTo(last.x, last.y);
            ctx.lineTo(first.x, first.y);
            ctx.stroke();
          }
          ctx.restore();
          drawRoundedTag(last.x + 14, last.y + 14, '蓝线圈选 · 元素组', true);
        }
      }
    }

    // 4. Short, restrained electric-blue light trail
    drawRestrainedLightTrail(now);

    // 5. Subtle Shake-to-Wake cursor pulse (Dose 1 amber / Dose 2 violet-cyan)
    if (state.scoutPulse) {
      const elapsed = now - state.scoutPulse.startTs;
      const dur = 420;
      if (elapsed >= dur) {
        state.scoutPulse = null;
      } else {
        const t = Math.max(0, Math.min(1, elapsed / dur));
        const ease = 1 - Math.pow(1 - t, 3);
        const c = toCssPt(state.scoutPulse.x, state.scoutPulse.y);
        const isDose2 = state.scoutPulse.tier >= 2;
        const color = isDose2 ? '168, 85, 247' : '245, 158, 11';
        const r = 12 + ease * (isDose2 ? 44 : 32);
        ctx.save();
        ctx.strokeStyle = `rgba(${color}, ${((1 - t) * 0.85).toFixed(3)})`;
        ctx.shadowColor = `rgba(${color}, 0.72)`;
        ctx.shadowBlur = 10;
        ctx.lineWidth = Math.max(1.0, 2.4 * (1 - t));
        ctx.beginPath();
        ctx.arc(c.x, c.y, r, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();
      }
    }
  }

  function needsAnimationLoop() {
    if (!state.active) return false;
    if (state.scoutPulse && performance.now() - state.scoutPulse.startTs < 440) return true;
    if (state.scan.active) {
      const now = performance.now();
      for (const item of state.scan.revealed) {
        if (now - item.revealedAt < 480) return true;
      }
    }
    if (state.trail.length > 0) return true;
    if (
      state.liveStroke.length > 1 &&
      state.liveStrokeColor === 'blue' &&
      state.blueGesture.mode === 'lasso' &&
      state.blueGesture.morphStartTs > 0 &&
      performance.now() - state.blueGesture.morphStartTs < 170
    ) {
      return true;
    }
    if (state.dwell && !state.dwell.unlocked && state.liveStroke.length === 0 && !state.liveDrag) return true;
    return false;
  }

  function scheduleAnimTick() {
    if (state.rafId || !state.active) return;
    const tick = (now) => {
      state.rafId = 0;
      redraw(now);
      if (needsAnimationLoop()) {
        state.rafId = window.requestAnimationFrame(tick);
      }
    };
    state.rafId = window.requestAnimationFrame(tick);
  }

  function stopAnimLoop() {
    if (state.rafId) {
      window.cancelAnimationFrame(state.rafId);
      state.rafId = 0;
    }
  }

  function updateCursor(x, y, skipLocalDwellReset) {
    if (typeof x !== 'number' || typeof y !== 'number') return;
    const now = performance.now();
    state.cursor = { x, y };
    positionStatusPill(state.cursor);
    state.trail.push({ x, y, ts: now });
    if (state.trail.length > MAX_TRAIL_POINTS) {
      state.trail.shift();
    }
    if (!skipLocalDwellReset && state.dwell && !state.dwell.unlocked) {
      const dx = x - state.dwell.originX;
      const dy = y - state.dwell.originY;
      if (dx * dx + dy * dy > BG_DWELL_JITTER_SQ) {
        state.dwell.originX = x;
        state.dwell.originY = y;
        state.dwell.startTs = now;
      }
    }
    scheduleAnimTick();
  }

  let statusPillEl = null;
  let statusPillTimer = null;
  let statusPillFadeTimer = null;

  function ensureStatusPillEl() {
    if (statusPillEl) return statusPillEl;
    if (typeof document === 'undefined' || !document.body) return null;
    const el = document.createElement('div');
    el.id = 'atp-cursor-status-pill';
    el.style.position = 'fixed';
    el.style.zIndex = '999999';
    el.style.pointerEvents = 'none';
    el.style.display = 'none';
    el.style.padding = '5px 10px';
    el.style.borderRadius = '999px';
    el.style.fontSize = '12px';
    el.style.fontWeight = '500';
    el.style.fontFamily = '"Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif';
    el.style.color = '#f8fafc';
    el.style.background = 'rgba(15, 23, 42, 0.86)';
    el.style.border = '1px solid rgba(56, 189, 248, 0.45)';
    el.style.boxShadow = '0 4px 16px rgba(0, 0, 0, 0.35)';
    el.style.backdropFilter = 'blur(8px)';
    el.style.whiteSpace = 'nowrap';
    el.style.transition = 'opacity 140ms ease';
    document.body.appendChild(el);
    statusPillEl = el;
    return el;
  }

  function positionStatusPill(cursorPt) {
    if (!statusPillEl || statusPillEl.style.display === 'none') return;
    const pt = cursorPt || state.cursor;
    if (!pt || typeof pt.x !== 'number' || typeof pt.y !== 'number') return;
    const dpr = resolveScale(window.devicePixelRatio);
    const cssX = (pt.x - state.monX) / dpr;
    const cssY = (pt.y - state.monY) / dpr;
    const vw = window.innerWidth || 1920;
    const vh = window.innerHeight || 1080;
    const w = statusPillEl.offsetWidth || 170;
    const h = statusPillEl.offsetHeight || 28;
    const left = Math.max(10, Math.min(vw - w - 12, cssX + 18));
    const top = Math.max(10, Math.min(vh - h - 12, cssY + 20));
    statusPillEl.style.left = Math.round(left) + 'px';
    statusPillEl.style.top = Math.round(top) + 'px';
  }

  function showCursorStatusPill(text, cursorPt, phase, durationMs = 2000) {
    const el = ensureStatusPillEl();
    if (!el) return;
    const prefix = phase === 'done' ? '✓ ' : '✦ ';
    el.textContent = prefix + String(text || '');
    el.style.borderColor =
      phase === 'done' ? 'rgba(52, 211, 153, 0.55)' : 'rgba(56, 189, 248, 0.5)';
    el.style.display = 'block';
    el.style.opacity = '1';
    positionStatusPill(cursorPt);
    if (statusPillTimer) {
      clearTimeout(statusPillTimer);
      statusPillTimer = null;
    }
    if (statusPillFadeTimer) {
      clearTimeout(statusPillFadeTimer);
      statusPillFadeTimer = null;
    }
    statusPillTimer = setTimeout(() => {
      statusPillTimer = null;
      if (statusPillEl) {
        statusPillEl.style.opacity = '0';
        statusPillFadeTimer = setTimeout(() => {
          statusPillFadeTimer = null;
          if (statusPillEl && statusPillEl.style.opacity === '0') {
            statusPillEl.style.display = 'none';
          }
        }, 160);
      }
    }, Math.max(400, Number(durationMs) || 2000));
  }

  function hideCursorStatusPill() {
    if (statusPillTimer) {
      clearTimeout(statusPillTimer);
      statusPillTimer = null;
    }
    if (statusPillFadeTimer) {
      clearTimeout(statusPillFadeTimer);
      statusPillFadeTimer = null;
    }
    if (statusPillEl) {
      statusPillEl.style.display = 'none';
      statusPillEl.style.opacity = '0';
    }
  }

  function showToast(text, durationMs = 1500) {
    if (!toastEl) return;
    toastEl.textContent = text;
    toastEl.style.display = 'block';
    if (state.toastTimer) clearTimeout(state.toastTimer);
    state.toastTimer = setTimeout(() => {
      toastEl.style.display = 'none';
    }, durationMs);
  }

  function composeScreenshot(payload) {
    const tauriCore = window.__TAURI__ && window.__TAURI__.core;
    if (!tauriCore || !payload || !payload.id) return;
    if (!payload.pngBase64) {
      tauriCore.invoke('overlay_compose_done', { id: payload.id, dataUrl: '' }).catch(() => {});
      return;
    }
    const img = new Image();
    img.onload = () => {
      const off = document.createElement('canvas');
      off.width = img.width;
      off.height = img.height;
      const octx = off.getContext('2d');
      if (!octx) {
        tauriCore.invoke('overlay_compose_done', { id: payload.id, dataUrl: '' }).catch(() => {});
        return;
      }
      octx.drawImage(img, 0, 0);

      const ox = payload.originX || 0;
      const oy = payload.originY || 0;
      let badgeX = 24;
      let badgeY = 24;

      // If Green-Brush Scan Inspection View is active (or just finished within 3s before pen:hide),
      // composite the yellow-water mask + emerged blue boxes onto the annotated screenshot so
      // right-drag red doodle screenshots faithfully show the blue scan frames (while clean screenshot stays untouched!).
      const scanSnap = state.scan.active
        ? {
            monX: state.monX,
            monY: state.monY,
            scale: getEffectiveScale(),
            revealed: state.scan.revealed,
          }
        : lastScanSnapshotForCompose && performance.now() - lastScanSnapshotForCompose.ts < 3000
          ? lastScanSnapshotForCompose
          : null;
      if (scanSnap) {
        if (Array.isArray(scanSnap.revealed) && scanSnap.revealed.length > 0) {
          octx.save();
          octx.lineWidth = 2;
          for (const item of scanSnap.revealed) {
            if (!item || !item.rect) continue;
            if (Array.isArray(item.polygon) && item.polygon.length >= 3) {
              octx.fillStyle = 'rgba(224, 242, 254, 0.12)';
              octx.strokeStyle = '#22d3ee';
              octx.lineWidth = 2.4;
              octx.beginPath();
              octx.moveTo(item.polygon[0][0] - ox, item.polygon[0][1] - oy);
              for (let i = 1; i < item.polygon.length; i += 1) {
                octx.lineTo(item.polygon[i][0] - ox, item.polygon[i][1] - oy);
              }
              octx.closePath();
              octx.fill();
              octx.stroke();
              continue;
            }
            const bx = item.rect.x - ox;
            const by = item.rect.y - oy;
            const bw = item.rect.w;
            const bh = item.rect.h;
            if (bw <= 2 || bh <= 2) continue;
            octx.fillStyle = 'rgba(255, 255, 255, 0.08)';
            octx.strokeStyle =
              item.semanticKind === 'ui_vlm_fixed'
                ? '#818cf8'
                : item.isExpandable
                  ? '#60a5fa'
                  : '#38bdf8';
            octx.lineWidth = 2;
            octx.beginPath();
            octx.roundRect(bx, by, bw, bh, 6);
            octx.fill();
            octx.stroke();
          }
          octx.restore();
        }
      }

      const isBlue = payload.color === 'blue';
      const accentColor = isBlue ? '#0084ff' : '#ef4444';

      // Draw individual foreground element boxes (e.g. blue box/lasso element groups)
      if (Array.isArray(payload.itemRects) && payload.itemRects.length > 0) {
        octx.save();
        octx.strokeStyle = isBlue ? '#38bdf8' : '#ef4444';
        octx.lineWidth = 2;
        for (const ir of payload.itemRects) {
          if (!ir || ir.w <= 2 || ir.h <= 2) continue;
          octx.strokeRect(ir.x - ox, ir.y - oy, ir.w, ir.h);
        }
        octx.restore();
      }

      octx.strokeStyle = accentColor;
      octx.lineWidth = 3;
      octx.lineCap = 'round';
      octx.lineJoin = 'round';

      let composedByGeometry = false;
      if (hasValidGeometry(payload.geometry)) {
        const res = drawCapturedGeometry(octx, payload.geometry, {
          mapPt: (px, py) => ({ x: px - ox, y: py - oy }),
          mapRect: (r) => ({ x: r.x - ox, y: r.y - oy, w: r.w, h: r.h }),
          coordScale: 1,
          isBackground: false,
          isPicked: true,
          accentColor,
          strokeStyle: accentColor,
          glowColor: isBlue ? 'rgba(0, 136, 255, 0.88)' : 'rgba(239, 68, 68, 0.65)',
          fillStyle: isBlue ? 'rgba(56, 189, 248, 0.08)' : 'rgba(239, 68, 68, 0.08)',
          lineWidth: 3,
          vp: null,
        });
        if (res.drawn) {
          composedByGeometry = true;
          if (res.badgeAnchor) {
            badgeX = Math.max(16, Math.min(off.width - 16, res.badgeAnchor.x));
            badgeY = Math.max(16, Math.min(off.height - 16, res.badgeAnchor.y));
          }
        }
      }

      if (!composedByGeometry && Array.isArray(payload.strokes) && payload.strokes.length > 1) {
        octx.beginPath();
        octx.moveTo(payload.strokes[0].x - ox, payload.strokes[0].y - oy);
        for (let i = 1; i < payload.strokes.length; i += 1) {
          octx.lineTo(payload.strokes[i].x - ox, payload.strokes[i].y - oy);
        }
        octx.stroke();
        badgeX = Math.max(16, Math.min(off.width - 16, payload.strokes[0].x - ox + 14));
        badgeY = Math.max(16, Math.min(off.height - 16, payload.strokes[0].y - oy - 14));
      } else if (!composedByGeometry && payload.rect) {
        const rx = payload.rect.x - ox;
        const ry = payload.rect.y - oy;
        octx.strokeRect(rx, ry, payload.rect.w, payload.rect.h);
        badgeX = Math.max(16, Math.min(off.width - 16, rx + payload.rect.w + 10));
        badgeY = Math.max(16, Math.min(off.height - 16, ry - 8));
      }

      if (payload.n) {
        octx.fillStyle = accentColor;
        octx.beginPath();
        octx.arc(badgeX, badgeY, 13, 0, Math.PI * 2);
        octx.fill();
        octx.fillStyle = '#ffffff';
        octx.font = '700 14px system-ui, sans-serif';
        octx.textAlign = 'center';
        octx.textBaseline = 'middle';
        octx.fillText(String(payload.n), badgeX, badgeY + 0.5);
      }

      const dataUrl = off.toDataURL('image/png');
      tauriCore.invoke('overlay_compose_done', { id: payload.id, dataUrl }).catch(() => {});
    };
    img.onerror = () => {
      tauriCore.invoke('overlay_compose_done', { id: payload.id, dataUrl: '' }).catch(() => {});
    };
    img.src = 'data:image/png;base64,' + payload.pngBase64;
  }

  const MAX_BIND_RETRIES = 75;
  let bindRetries = 0;
  let bindRetryTimer = null;
  let disposed = false;
  const unlistenFns = [];

  const handleResize = () => redraw();
  window.addEventListener('resize', handleResize);

  function resetSessionState(opts) {
    const preserveScanSnapshot = Boolean(opts && opts.preserveScanSnapshot);
    stopAnimLoop();
    if (preserveScanSnapshot) {
      clearScanLayer();
    } else {
      state.scan.active = false;
      state.scan.revealed = [];
      state.scan.revealedSet = new Set();
      lastScanSnapshotForCompose = null;
    }
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
    if (toastEl) toastEl.style.display = 'none';
    hideCursorStatusPill();
    state.cursor = null;
    state.hover = null;
    state.dwell = null;
    state.trail = [];
    state.liveStroke = [];
    state.liveStrokeColor = 'blue';
    state.blueGesture = { mode: 'box', morphStartTs: 0, lastBox: null };
    state.liveDrag = null;
    state.pickedItems = [];
    state.activeOwnerHwnd = 0;
    state.removedPickIds = new Set();
    state.frozenBackdrop = null;
    state.scoutPulse = null;
  }

  function disposeOverlay() {
    if (disposed) return;
    disposed = true;
    if (bindRetryTimer) {
      clearTimeout(bindRetryTimer);
      bindRetryTimer = null;
    }
    state.active = false;
    resetSessionState({ preserveScanSnapshot: false });
    window.removeEventListener('resize', handleResize);
    while (unlistenFns.length > 0) {
      const fn = unlistenFns.pop();
      try {
        if (typeof fn === 'function') fn();
      } catch (_err) {}
    }
  }
  window.addEventListener('beforeunload', disposeOverlay);

  function registerListener(evApi, name, handler) {
    const res = evApi.listen(name, handler);
    if (res && typeof res.then === 'function') {
      res.then((unlisten) => {
        if (typeof unlisten !== 'function') return;
        if (disposed) {
          try { unlisten(); } catch (_err) {}
        } else {
          unlistenFns.push(unlisten);
        }
      }).catch(() => {});
    }
  }

  function requestDraw() {
    if (!state.rafId) {
      scheduleAnimTick();
    }
  }

  function bindEvents() {
    bindRetryTimer = null;
    if (disposed) return;
    const evApi = window.__TAURI__ && window.__TAURI__.event;
    if (!evApi || typeof evApi.listen !== 'function') {
      if (bindRetries < MAX_BIND_RETRIES) {
        bindRetries += 1;
        bindRetryTimer = setTimeout(bindEvents, 80);
      }
      return;
    }

    registerListener(evApi, 'pen:show', (ev) => {
      const p = ev.payload || {};
      resetSessionState({ preserveScanSnapshot: false });
      state.active = true;
      state.monX = 0;
      state.monY = 0;
      state.monW = 0;
      state.monH = 0;
      applyMonitorSpace(p, { resetScale: true });
      state.activeOwnerHwnd = normalizeOwnerHwnd(p.activeOwnerHwnd);
      state.cursor = p.cursor && typeof p.cursor.x === 'number' ? p.cursor : null;
      if (hasValidGeometry(p.geometry) || isValidScreenRect(p.rect)) {
        state.hover = {
          ok: true,
          kind: p.kind || 'element',
          rect: p.rect || null,
          geometry: hasValidGeometry(p.geometry) ? p.geometry : null,
          label: typeof p.label === 'string' ? p.label : '',
          cursor: state.cursor,
        };
      }
      redraw();
    });

    registerListener(evApi, 'pen:relocate', (ev) => {
      const p = ev.payload || {};
      applyMonitorSpace(p, { resetScale: false });
      // Clear previous-monitor trail so cross-screen relocation never draws a giant connecting streak
      state.trail = [];
      if (p.cursor && typeof p.cursor.x === 'number' && typeof p.cursor.y === 'number') {
        state.cursor = { x: p.cursor.x, y: p.cursor.y };
        positionStatusPill(state.cursor);
      }
      redraw();
    });

    registerListener(evApi, 'pen:cursor', (ev) => {
      const p = ev.payload || {};
      applyMonitorSpace(p, { resetScale: false });
      const syncedDwell =
        typeof p.x === 'number' && typeof p.y === 'number'
          ? syncDwellFromCursorPayload(p, p.x, p.y, performance.now())
          : false;
      updateCursor(p.x, p.y, syncedDwell);
    });

    registerListener(evApi, 'pen:hover', (ev) => {
      const h = ev.payload || null;
      if (h) {
        applyMonitorSpace(h, { resetScale: false });
      }
      state.hover = h;
      if (h && h.cursor && typeof h.cursor.x === 'number') {
        state.cursor = h.cursor;
      }

      const cur = state.cursor || (h && h.cursor) || { x: 0, y: 0 };
      syncDwellFromHoverPayload(h, cur, performance.now());
      requestDraw();
    });

    const handlePenStrokeOrDrag = (ev) => {
      const p = ev.payload || {};
      if (p.mode === 'word_text' || p.mode === 'excel_box') {
        state.liveStroke = [];
        state.liveDrag = { mode: p.mode, start: p.start, end: p.end };
      } else {
        state.liveDrag = null;
        const pts = Array.isArray(p.points) ? p.points : [];
        const nextColor = p.color === 'red' || p.mode === 'red_doodle' ? 'red' : 'blue';
        const isFresh =
          pts.length <= 2 ||
          state.liveStroke.length === 0 ||
          state.liveStrokeColor !== nextColor ||
          pts.length < state.liveStroke.length;
        if (isFresh) {
          state.blueGesture = { mode: 'box', morphStartTs: 0, lastBox: null };
        }
        state.liveStrokeColor = nextColor;
        state.liveStroke = pts;
        if (nextColor === 'blue') {
          const prevMode = state.blueGesture.mode;
          const nextMode = resolveBlueGestureMode(p, pts);
          if (nextMode === 'lasso' && prevMode !== 'lasso') {
            state.blueGesture.morphStartTs = performance.now();
          } else if (nextMode === 'box') {
            state.blueGesture.morphStartTs = 0;
          }
          state.blueGesture.mode = nextMode;
        }
      }
      state.trail = [];
      state.dwell = null;
      requestDraw();
    };

    registerListener(evApi, 'pen:stroke', handlePenStrokeOrDrag);
    registerListener(evApi, 'pen:drag', handlePenStrokeOrDrag);

    registerListener(evApi, 'pen:picked', (ev) => {
      const p = ev.payload || {};
      state.liveStroke = [];
      state.blueGesture = { mode: 'box', morphStartTs: 0, lastBox: null };
      state.liveDrag = null;
      const itemId = typeof p.id === 'string' && p.id.length > 0 ? p.id : null;
      if (itemId && state.removedPickIds.has(itemId)) {
        redraw();
        return;
      }
      const ownerHwnd = normalizeOwnerHwnd(p.ownerHwnd);
      if (ownerHwnd !== 0 && !p.ownerIsOwnApp) {
        state.activeOwnerHwnd = ownerHwnd;
      }
      const existingIdx =
        itemId !== null ? state.pickedItems.findIndex((it) => it && it.id === itemId) : -1;
      if (existingIdx >= 0) {
        state.pickedItems[existingIdx] = p;
      } else {
        state.pickedItems.push(p);
      }
      redraw();
    });

    registerListener(evApi, 'pick-captured', (ev) => {
      const p = ev.payload || {};
      if (!hasValidGeometry(p.geometry) && !isValidScreenRect(p.rect)) return;
      state.liveStroke = [];
      state.blueGesture = { mode: 'box', morphStartTs: 0, lastBox: null };
      state.liveDrag = null;
      const itemId = typeof p.id === 'string' && p.id.length > 0 ? p.id : null;
      if (itemId && state.removedPickIds.has(itemId)) {
        redraw();
        return;
      }
      const existingIdx =
        itemId !== null ? state.pickedItems.findIndex((it) => it && it.id === itemId) : -1;
      const prev = existingIdx >= 0 ? state.pickedItems[existingIdx] : null;
      const ownerHwnd = normalizeOwnerHwnd(p.ownerHwnd) || normalizeOwnerHwnd(prev && prev.ownerHwnd);
      const ownerIsOwnApp =
        typeof p.ownerIsOwnApp === 'boolean'
          ? p.ownerIsOwnApp
          : Boolean(prev && prev.ownerIsOwnApp);
      if (ownerHwnd !== 0 && !ownerIsOwnApp) {
        state.activeOwnerHwnd = ownerHwnd;
      }
      const entry = {
        id: itemId,
        n: p.n || p.seq || (prev ? prev.n : state.pickedItems.length + 1),
        geometry: hasValidGeometry(p.geometry) ? p.geometry : null,
        rect: p.rect || null,
        color: p.color || (prev && prev.color) || 'blue',
        mode: p.mode || (prev && prev.mode) || null,
        label: p.displayName || p.title || '',
        ownerHwnd,
        ownerIsOwnApp,
      };
      if (existingIdx >= 0) {
        state.pickedItems[existingIdx] = entry;
      } else {
        state.pickedItems.push(entry);
      }
      redraw();
    });

    registerListener(evApi, 'pen:sync_picked', (ev) => {
      const next = syncPickedItems(state.pickedItems, ev.payload || {}, state.removedPickIds);
      state.pickedItems = next;
      redraw();
    });

    registerListener(evApi, 'pen:active_window', (ev) => {
      const p = ev.payload || {};
      const nextOwner = normalizeOwnerHwnd(p.ownerHwnd);
      if (nextOwner !== 0 && nextOwner !== state.activeOwnerHwnd) {
        state.activeOwnerHwnd = nextOwner;
        redraw();
      }
    });

    registerListener(evApi, 'pen:clear_stroke', () => {
      state.liveStroke = [];
      state.blueGesture = { mode: 'box', morphStartTs: 0, lastBox: null };
      state.liveDrag = null;
      redraw();
    });

    registerListener(evApi, 'pen:toast', (ev) => {
      const p = ev.payload || {};
      if (p.text) showToast(p.text, p.durationMs || 1500);
    });

    registerListener(evApi, 'pen:status_hint', (ev) => {
      const p = ev.payload || {};
      if (p.text) {
        showCursorStatusPill(p.text, p.cursor, p.phase || 'working', p.durationMs || 2000);
      }
    });

    registerListener(evApi, 'pen:scout_pulse', (ev) => {
      const p = ev.payload || {};
      if (typeof p.x === 'number' && typeof p.y === 'number') {
        state.scoutPulse = {
          tier: Number(p.tier) || 1,
          x: p.x,
          y: p.y,
          startTs: performance.now(),
        };
        scheduleAnimTick();
      }
    });

    registerListener(evApi, 'pen:scan_clear', () => {
      clearScanLayer();
      redraw();
    });

    registerListener(evApi, 'pen:scan_reveal', (ev) => {
      const p = ev.payload || {};
      const items = Array.isArray(p.items) ? p.items : [];
      const replaceKeys = Array.isArray(p.replaceKeys) ? p.replaceKeys : [];
      if (items.length === 0 && replaceKeys.length === 0) return;
      state.scan.active = true;
      let replacedAny = false;
      if (replaceKeys.length > 0) {
        const dropSet = new Set(replaceKeys.map(String));
        const beforeLen = state.scan.revealed.length;
        state.scan.revealed = state.scan.revealed.filter((ex) => {
          if (ex && dropSet.has(ex.key)) {
            state.scan.revealedSet.delete(ex.key);
            return false;
          }
          return true;
        });
        replacedAny = state.scan.revealed.length !== beforeLen;
      }
      const baseNow = performance.now();
      let added = 0;
      const overlapsExisting = (nr) => {
        for (const ex of state.scan.revealed) {
          const r = ex && ex.rect;
          if (!r) continue;
          const ix0 = Math.max(nr.x, r.x);
          const iy0 = Math.max(nr.y, r.y);
          const ix1 = Math.min(nr.x + nr.w, r.x + r.w);
          const iy1 = Math.min(nr.y + nr.h, r.y + r.h);
          const iw = Math.max(0, ix1 - ix0);
          const ih = Math.max(0, iy1 - iy0);
          if (iw > 0 && ih > 0) {
            const inter = iw * ih;
            const minArea = Math.max(1, Math.min(nr.w * nr.h, r.w * r.h));
            if (inter / minArea >= 0.38) return true;
          }
        }
        return false;
      };
      for (const it of items) {
        if (!it || !it.rect) continue;
        const k = String(it.key || `${it.rect.x}:${it.rect.y}:${it.rect.w}:${it.rect.h}`);
        const isPhoto = it.semanticKind === 'photo_object';
        // CRITICAL: Never drop replacement items via overlapsExisting after deleting replaceKeys!
        if (state.scan.revealedSet.has(k) || (!isPhoto && !replacedAny && overlapsExisting(it.rect))) continue;
        state.scan.revealedSet.add(k);
        // Stagger emergence slightly (20ms each, capped at 320ms) so buttons visibly rise one by one!
        const delay = replacedAny ? 0 : Math.min(320, added * 20);
        state.scan.revealed.push({
          key: k,
          rect: it.rect,
          polygon: Array.isArray(it.polygon) && it.polygon.length >= 3 ? it.polygon : null,
          semanticKind: it.semanticKind || 'ui',
          label: it.label || '',
          isExpandable: Boolean(it.isExpandable),
          revealedAt: baseNow + delay,
        });
        added += 1;
      }
      if (added > 0 || replacedAny) scheduleAnimTick();
    });

    registerListener(evApi, 'pen:compose', (ev) => {
      composeScreenshot(ev.payload);
    });

    registerListener(evApi, 'pen:hide', () => {
      state.active = false;
      resetSessionState({ preserveScanSnapshot: true });
      redraw();
    });

    registerListener(evApi, 'pen:frozen_frame', (ev) => {
      const p = ev.payload || {};
      if (!p.dataUrl) {
        state.frozenBackdrop = null;
        redraw();
        return;
      }
      if (typeof Image !== 'function') return;
      const img = new Image();
      const entry = {
        img,
        loaded: false,
        originX: Number(p.originX) || state.monX || 0,
        originY: Number(p.originY) || state.monY || 0,
        w: Number(p.w) || state.monW || 0,
        h: Number(p.h) || state.monH || 0,
        reason: String(p.reason || 'transient_popup'),
      };
      state.frozenBackdrop = entry;
      img.onload = () => {
        if (state.frozenBackdrop === entry) {
          entry.loaded = true;
          redraw();
        }
      };
      img.onerror = () => {
        if (state.frozenBackdrop === entry) {
          state.frozenBackdrop = null;
        }
      };
      img.src = p.dataUrl;
    });
  }

  bindEvents();
})();
