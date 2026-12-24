// Настройки браузера AgOS по умолчанию. То, что задаёт политика, лежит в policies.json.

// Вид берётся из /usr/share/agos/browser/chrome.
pref("toolkit.legacyUserProfileCustomizations.stylesheets", true, locked);
pref("browser.nova.enabled", false);
pref("browser.tabs.inTitlebar", 1);
pref("browser.uidensity", 0);
pref("ui.systemUsesDarkTheme", 1);
pref("browser.theme.content-theme", 0);
pref("browser.theme.toolbar-theme", 0);
pref("font.name-list.sans-serif.x-western", "Inter, Liberation Sans, sans-serif");
pref("font.name-list.sans-serif.x-cyrillic", "Inter, Liberation Sans, sans-serif");
pref("browser.toolbars.bookmarks.visibility", "never");

// Флешка маленькая: кэш на диске не больше 256 МиБ.
pref("browser.cache.disk.smart_size.enabled", false);
pref("browser.cache.disk.capacity", 262144);
// Рядом работает модель ИИ: меньше процессов, лишние вкладки засыпают сами.
pref("dom.ipc.processCount", 4);
pref("dom.ipc.processPrelaunch.fission.number", 1);
pref("browser.tabs.unloadOnLowMemory", true);

// Перевод интерфейса с нашим именем: подпись Mozilla на нём уже не сходится.
// Дополнения человека по-прежнему ставятся только с подписью.
pref("extensions.langpacks.signatures.required", false);
