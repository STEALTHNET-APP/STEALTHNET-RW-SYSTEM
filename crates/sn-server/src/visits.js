(function () {
  var root = document.documentElement;
  var metrika = Number(root.getAttribute('data-metrika')) || 0;
  var google = root.getAttribute('data-google') || '';
  var metrikaOn = false;
  var googleOn = false;

  function load(src) {
    var script = document.createElement('script');
    script.async = true;
    script.src = src;
    document.head.appendChild(script);
  }

  function toMetrika(visit) {
    if (!metrikaOn) {
      metrikaOn = true;
      window.ym =
        window.ym ||
        function () {
          (window.ym.a = window.ym.a || []).push(arguments);
        };
      window.ym.l = Date.now();
      window.ym(metrika, 'init', { defer: true, webvisor: false, clickmap: false, trackLinks: false, childIframe: false });
      load('https://mc.yandex.ru/metrika/tag.js');
    }
    window.ym(metrika, 'hit', visit.url, { title: visit.title, referer: visit.referrer });
  }

  function gtag() {
    window.dataLayer.push(arguments);
  }

  function toGoogle(visit) {
    var page = { page_location: visit.url, page_referrer: visit.referrer, page_title: visit.title };
    if (!googleOn) {
      googleOn = true;
      window.dataLayer = window.dataLayer || [];
      gtag('js', new Date());
      gtag('set', page);
      gtag('config', google, { send_page_view: false, allow_google_signals: false, allow_ad_personalization_signals: false });
      load('https://www.googletagmanager.com/gtag/js?id=' + encodeURIComponent(google));
    } else {
      gtag('set', page);
    }
    gtag('event', 'page_view', page);
  }

  window.addEventListener('message', function (event) {
    var visit = event.data;
    if (event.source !== window.parent || event.origin !== location.origin || !visit || visit.kind !== 'sn-visit') {
      return;
    }
    if (typeof visit.url !== 'string' || visit.url.indexOf(location.origin + '/') !== 0 || !Array.isArray(visit.to)) {
      return;
    }
    document.title = visit.title;
    if (metrika && visit.to.indexOf('metrika') !== -1) {
      toMetrika(visit);
    }
    if (google && visit.to.indexOf('google') !== -1) {
      toGoogle(visit);
    }
  });
})();
