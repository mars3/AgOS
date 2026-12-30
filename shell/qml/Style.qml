pragma Singleton
// Числа общего стиля. Источник один: style/agos.css.
import QtQuick
import Quickshell
import Quickshell.Io

Singleton {
    id: style

    readonly property string dir: Quickshell.env("AGOS_STYLE") || "/usr/share/agos/style"
    readonly property var css: {
        const all = {};
        const line = /--agos-([a-z-]+):\s*([^;]+);/g;
        const text = file.text();
        for (let found = line.exec(text); found; found = line.exec(text))
            all[found[1]] = found[2];
        return all;
    }
    function px(name) { return parseFloat(css[name]); }
    // CSS пишет прозрачность последней, Qt первой.
    function color(name) {
        const parts = css[name].match(/rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/);
        return parts ? Qt.rgba(parts[1] / 255, parts[2] / 255, parts[3] / 255, parseFloat(parts[4])) : Qt.color(css[name]);
    }
    // Вид, который выбрали человек или ИИ (ADR 0065). Пусто: всё из agos.css.
    // У экрана блокировки связи с agos-shell нет: он всегда обычный.
    readonly property var look: Quickshell.env("AGOS_UI") ? Core.look : ({})
    function own(name) { return (look.colors || ({}))[name]; }
    function paint(name) { return own(name) ? Qt.color(own(name)) : color(name); }
    readonly property real textScale: look.textSize || 1
    readonly property real cornerScale: look.corners >= 0 ? look.corners / px("radius-card") : 1
    // Наложение поверх фона: белое на тёмном, тёмное на светлом.
    function veil(alpha) { return fade(text, alpha); }
    readonly property real glassTopAlpha: look.glass >= 0 ? look.glass : color("glass-top").a
    function fade(color, alpha) { return Qt.rgba(color.r, color.g, color.b, alpha); }

    readonly property color bg: own("background") ? Qt.color(own("background")) : color("bg")
    readonly property color bar: paint("bar")
    readonly property color surface: paint("surface")
    readonly property color line: own("background") ? veil(0.14) : color("line")
    readonly property color text: paint("text")
    readonly property color muted: paint("muted")
    readonly property color accent: paint("accent")
    readonly property color accentHover: own("accent") ? Qt.lighter(accent, 1.1) : color("accent-hover")
    readonly property color onAccent: !own("accent") ? color("on-accent") : accent.r * 0.3 + accent.g * 0.6 + accent.b * 0.1 > 0.45 ? "#14120c" : "#ffffff"
    // Светлый фон: обычный красный на нём не читается.
    readonly property color danger: bg.r * 0.3 + bg.g * 0.6 + bg.b * 0.1 > 0.45 ? Qt.darker(color("danger"), 1.9) : color("danger")
    readonly property color selection: fade(accent, 0.35)
    readonly property color glassTop: veil(glassTopAlpha)
    readonly property color glassBottom: veil(glassTopAlpha * 0.46)
    readonly property color glassLine: veil(color("glass-line").a)

    readonly property string font: look.font || css["font"].replace(/"/g, "")
    readonly property int big: Math.round(px("size-big") * textScale)
    readonly property int body: Math.round(px("size-body") * textScale)
    readonly property int small: Math.round(px("size-small") * textScale)
    readonly property int radiusField: Math.round(px("radius-field") * cornerScale)
    readonly property int radiusCard: Math.round(px("radius-card") * cornerScale)
    readonly property int radiusButton: Math.round(px("radius-button") * cornerScale)
    readonly property int touch: px("touch")
    readonly property int icon: px("icon")
    readonly property int gap: look.gaps >= 0 ? look.gaps : px("gap")

    // Без видеокарты каждый кадр рисует процессор: там ничего не движется.
    readonly property bool still: Quickshell.env("QT_QUICK_BACKEND") === "software" || look.animations === false
    readonly property int motion: still ? 0 : px("motion")
    readonly property int slide: still ? 0 : 260

    function tone(name) { return name === "accent" ? accent : name === "danger" ? danger : name === "text" ? text : muted; }

    FileView { id: file; path: style.dir + "/agos.css"; blockLoading: true }
}
