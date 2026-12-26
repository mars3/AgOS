/* globals DarkReader */
// Тёмный вид одной страницы. Сайт со своей тёмной темой не перекрашивается.
var agosDark = (() => {
  // Опыт: что из этого облегчает страницу.
  const LATE = false, IMAGES = true, FRAMES = true;
  // --agos-bg и --agos-text из style/agos.css
  const THEME = { darkSchemeBackgroundColor: "#07080d", darkSchemeTextColor: "#f1f1f6" };
  // Чёрные надписи и значки Википедии: движок оставляет их чёрными.
  const FIXES = { invert: [".mw-logo-wordmark", ".mw-logo-tagline", ".vector-icon"], css: "", ignoreInlineStyle: [], ignoreImageAnalysis: IMAGES ? [] : ["*"], ignoreCSSUrl: [], disableStyleSheetsProxy: false, disableCustomElementRegistryProxy: false };
  const canPaint = /html/.test(document.contentType) && (FRAMES || window === top);
  let wanted = false;

  DarkReader.setFetchMethod(async url => new Response(await browser.runtime.sendMessage({ load: url })));

  function paint(on) {
    if (on !== DarkReader.isEnabled()) {
      on ? DarkReader.enable(THEME, FIXES) : DarkReader.disable();
    }
  }

  // Яркость цвета от 0 до 1, у прозрачного null.
  function brightness(color) {
    const [r, g, b, a = 1] = (color.match(/[\d.]+/g) ?? []).map(Number);
    return a < 0.5 || b === undefined ? null : (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  }

  function lightness(x, y) {
    for (const element of document.elementsFromPoint(x, y)) {
      const value = brightness(getComputedStyle(element).backgroundColor);
      if (value !== null) {
        return value;
      }
    }
    // Фона нет нигде: видна подложка браузера.
    return /dark/.test(getComputedStyle(document.documentElement).colorScheme) ? 0 : 1;
  }

  // Тёмный ли сайт сам, без наших стилей. Они выключаются и включаются за один
  // проход, на экране этого не видно.
  function darkByItself() {
    const still = document.createElement("style");
    still.className = "darkreader";
    still.textContent = "*, *::before, *::after { transition: none !important; }";
    document.documentElement.append(still);
    const ours = [...document.querySelectorAll("style.darkreader")].filter(s => s !== still && s.sheet && !s.sheet.disabled);
    ours.forEach(s => (s.sheet.disabled = true));
    let dark = 0;
    const points = [[0.5, 0.5], [0.5, 0.15], [0.5, 0.85], [0.04, 0.5], [0.96, 0.5]];
    for (const [x, y] of points) {
      dark += lightness(x * innerWidth, y * innerHeight) < 0.4;
    }
    ours.forEach(s => (s.sheet.disabled = false));
    still.remove();
    return dark > points.length / 2;
  }

  // Рамка со своей тёмной темой внутри тёмной страницы: без этой пометки браузер
  // закрашивает её прозрачные края белым.
  let mark = null;
  function matchParent(on) {
    if (on && !mark && window !== top) {
      mark = document.createElement("style");
      mark.textContent = ":root { color-scheme: dark; }";
      document.documentElement.append(mark);
    } else if (!on) {
      mark?.remove();
      mark = null;
    }
  }

  // Пока сайт загружается, только тёмная подложка: движок нужен не всем.
  let cover = null;
  function uncover() {
    cover?.remove();
    cover = null;
  }

  function check() {
    uncover();
    if (wanted && canPaint && document.body && innerWidth && innerHeight) {
      const dark = darkByItself();
      paint(!dark);
      matchParent(dark);
    }
  }

  document.addEventListener("DOMContentLoaded", check);
  addEventListener("load", () => {
    check();
    // Многие сайты рисуют себя уже после загрузки.
    setTimeout(check, 1500);
  });

  return on => {
    wanted = on;
    if (canPaint) {
      uncover();
      if (LATE && on && document.readyState === "loading") {
        cover = document.createElement("style");
        cover.textContent = "html, body { background: #07080d !important; color: #f1f1f6 !important; }";
        document.documentElement.append(cover);
        setTimeout(() => cover && check(), 1500);
      } else {
        paint(on);
      }
      matchParent(false);
      if (document.readyState !== "loading") {
        // Сайт сам меняет тему чуть позже, чем мы её просим.
        setTimeout(check, 100);
      }
    }
  };
})();
agosDark(true);
