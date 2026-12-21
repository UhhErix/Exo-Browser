/*
 * Exo Browser darken-light-pages style injector.
 * Skips pages whose html/body background is already dark (luminance <= 0.6).
 */
(function () {
  var STYLE_ID = "__exo-darken__";
  try {
    var existing = document.getElementById(STYLE_ID);

    function parseColor(value) {
      if (!value) return null;
      var match = /^rgba?\(([^)]+)\)$/.exec(String(value).trim());
      if (!match) return null;
      var parts = match[1].split(/[,\s\/]+/).filter(Boolean).map(parseFloat);
      if (parts.length < 3) return null;
      var r = parts[0];
      var g = parts[1];
      var b = parts[2];
      var a = parts.length > 3 ? parts[3] : 1;
      if (!isFinite(r) || !isFinite(g) || !isFinite(b) || !isFinite(a)) return null;
      if (a <= 0) return null;
      if (a < 1) {
        r = r * a + 255 * (1 - a);
        g = g * a + 255 * (1 - a);
        b = b * a + 255 * (1 - a);
      }
      return [r, g, b];
    }

    function luminance(rgb) {
      function channel(c) {
        c = Math.max(0, Math.min(255, c)) / 255;
        return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
      }
      return 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
    }

    function backgroundLuminance(el) {
      if (!el) return null;
      try {
        var style = window.getComputedStyle(el);
        if (!style) return null;
        var rgb = parseColor(style.backgroundColor);
        return rgb ? luminance(rgb) : null;
      } catch (e) {
        return null;
      }
    }

    var lum = backgroundLuminance(document.documentElement);
    if (lum === null) lum = backgroundLuminance(document.body);
    if (lum === null) lum = 1;

    if (!(lum > 0.6)) {
      if (existing && existing.parentNode) existing.parentNode.removeChild(existing);
      return;
    }
    if (existing) return;

    var style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = [
      "html {",
      "  filter: invert(0.96) hue-rotate(180deg) !important;",
      "  background-color: #ffffff !important;",
      "}",
      "img, video, picture, canvas, svg image, [style*=\"background-image\"] {",
      "  filter: invert(1) hue-rotate(180deg) !important;",
      "}",
      "picture img {",
      "  filter: none !important;",
      "}",
      "iframe {",
      "  filter: invert(1) hue-rotate(180deg) !important;",
      "}"
    ].join("\n");
    (document.head || document.documentElement || document).appendChild(style);
  } catch (e) {
    /* never throw */
  }
})();