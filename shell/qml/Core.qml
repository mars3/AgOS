pragma Singleton
// Связь с agos-shell. Протокол описан в shell/src/link.rs.
import QtQuick
import Quickshell
import Quickshell.Io

Singleton {
    id: core

    property var home: ({})
    property var bar: ({})
    property var agents: ({})
    property var assist: ({})
    property var first: ({})
    property var setup: ({})
    property var lang: ({})
    property var look: ({})

    signal happened(string part, var what)

    function send(part, what, arg) {
        link.write(JSON.stringify({ part: part, do: what, arg: arg === undefined ? null : arg }) + "\n");
        link.flush();
    }

    // Надпись на выбранном языке (ADR 0073). По-русски таблица пуста.
    function t(text) {
        return (core.lang.words || {})[text] || text;
    }

    // Строка списка по ключу. Списки обновляются целиком, а плитки и вкладки остаются теми же.
    function find(list, id) {
        return (list || []).find(one => one.id === id) || ({});
    }
    function ids(list) {
        return (list || []).map(one => one.id);
    }

    Socket {
        id: link
        path: Quickshell.env("AGOS_UI")
        connected: true
        // Программа перезапустилась: подключаемся снова.
        onConnectedChanged: if (!connected) again.start()
        parser: SplitParser {
            onRead: line => {
                const said = JSON.parse(line);
                if (said.set)
                    core[said.part] = Object.assign({}, core[said.part], said.set);
                if (said.event)
                    core.happened(said.part, said.event);
            }
        }
    }
    Timer { id: again; interval: 500; onTriggered: link.connected = true }
}
