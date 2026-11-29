// @local/anything-to-prompt/lib/client.js — Lightweight DSH Session Deep-Link Helper
// Native Window Orchestrator edition: zero DOM hijacking, zero hand-drawn UI skins.
// Only handles `#atp_session=<sid>` URL fragments when opening a specific DSH conversation.

window.__ModuleLoader__.load({
  id: '@local/anything-to-prompt',
  factory() {
    function openSessionFromHash() {
      try {
        const hash = String(window.location.hash || '');
        const match = hash.match(/atp_session=([^&]+)/);
        if (!match || !match[1]) return;
        const sid = decodeURIComponent(match[1]).trim();
        if (!sid) return;
        const targetPath = '/chat/' + encodeURIComponent(sid);
        if (window.location.pathname !== targetPath) {
          window.history.pushState(null, '', targetPath);
          window.dispatchEvent(new PopStateEvent('popstate'));
        }
      } catch {}
    }

    if (typeof window !== 'undefined') {
      window.addEventListener('hashchange', openSessionFromHash);
      if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', () => setTimeout(openSessionFromHash, 120), { once: true });
      } else {
        setTimeout(openSessionFromHash, 120);
      }
    }

    return {};
  },
});
