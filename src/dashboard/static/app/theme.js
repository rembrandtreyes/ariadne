// Runs before first paint (classic script, CSP-safe): apply a saved theme so the page never flashes the wrong one.
(function () {
  try {
    var p = JSON.parse(localStorage.getItem('ariadne.prefs.v1') || '{}');
    if (p.theme === 'light' || p.theme === 'dark') document.documentElement.setAttribute('data-theme', p.theme);
  } catch (e) { /* storage blocked: follow the OS theme */ }
})();
