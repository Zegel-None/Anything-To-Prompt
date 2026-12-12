// @local/anything-to-prompt/lib/client.js — DSH 0.2.3+ Session Deep-Link Helper
// Resolves `#atp_session=<sid>` via Cordis uiWorkspace & layout services without touching DOM state.

window.__ModuleLoader__.load({
  id: '@local/anything-to-prompt',
  factory() {
    return {
      inject: ['uiWorkspace'],
      apply(ctx) {
        function openSessionFromHash() {
          try {
            const hash = String(window.location.hash || '');
            const match = hash.match(/atp_session=([^&]+)/);
            if (!match || !match[1]) return;
            const sid = decodeURIComponent(match[1]).trim();
            if (!sid) return;
            ctx.get?.('layout')?.selectPanel?.(null);
            ctx.uiWorkspace?.openSession?.(sid);
            const cleanUrl = window.location.pathname + window.location.search;
            window.history.replaceState(null, '', cleanUrl);
          } catch {}
        }

        ctx.effect(() => {
          if (typeof window === 'undefined') return undefined;
          const onHash = () => openSessionFromHash();
          window.addEventListener('hashchange', onHash);
          const timer = setTimeout(openSessionFromHash, 120);
          return () => {
            clearTimeout(timer);
            window.removeEventListener('hashchange', onHash);
          };
        }, 'anything-to-prompt:deep-link');
      },
    };
  },
});
