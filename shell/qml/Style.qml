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
    function fade(color, alpha) { return Qt.rgba(color.r, color.g, color.b, alpha); }
    function white(alpha) { return Qt.rgba(1, 1, 1, alpha); }

    readonly property color bg: color("bg")
    readonly property color bar: color("bar")
    readonly property color surface: color("surface")
    readonly property color line: color("line")
    readonly property color text: color("text")
    readonly property color muted: color("muted")
    readonly property color accent: color("accent")
    readonly property color accentHover: color("accent-hover")
    readonly property color onAccent: color("on-accent")
    readonly property color danger: color("danger")
    readonly property color selection: color("selection")
    readonly property color glassTop: color("glass-top")
    readonly property color glassBottom: color("glass-bottom")
    readonly property color glassLine: color("glass-line")

    readonly property string font: css["font"].replace(/"/g, "")
    readonly property int big: px("size-big")
    readonly property int body: px("size-body")
    readonly property int small: px("size-small")
    readonly property int radiusField: px("radius-field")
    readonly property int radiusCard: px("radius-card")
    readonly property int radiusButton: px("radius-button")
    readonly property int touch: px("touch")
    readonly property int icon: px("icon")
    readonly property int gap: px("gap")

    // Без видеокарты каждый кадр рисует процессор: там ничего не движется.
    readonly property bool still: Quickshell.env("QT_QUICK_BACKEND") === "software"
    readonly property int motion: still ? 0 : px("motion")
    readonly property int slide: still ? 0 : 260

    function tone(name) { return name === "accent" ? accent : name === "danger" ? danger : name === "text" ? text : muted; }

    FileView { id: file; path: style.dir + "/agos.css"; blockLoading: true }
}
