// Настройки браузера AgOS по умолчанию. То, что задаёт политика, лежит в policies.json.

// Вид берётся из /usr/share/agos/browser/chrome.
pref("toolkit.legacyUserProfileCustomizations.stylesheets", true, locked);
// Системные цвета меню и выделения. Светлым сайтам остаются обычные.
pref("ui.menu.dark", "#181a20");
pref("ui.menutext.dark", "#f1f1f6");
pref("ui.selecteditem.dark", "#2d2f37");
pref("ui.selecteditemtext.dark", "#f1f1f6");
pref("browser.nova.enabled", false);
pref("browser.tabs.inTitlebar", 1);
pref("browser.uidensity", 0);
pref("ui.systemUsesDarkTheme", 1);
pref("browser.theme.content-theme", 0);
pref("browser.theme.toolbar-theme", 0);
pref("font.name-list.sans-serif.x-western", "Exo 2, Liberation Sans, sans-serif");
pref("font.name-list.sans-serif.x-cyrillic", "Exo 2, Liberation Sans, sans-serif");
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

// Озвучки в системе пока нет: не сообщать об этом на каждом сайте.
pref("media.webspeech.synth.dont_notify_on_error", true);

// Плитки новой вкладки: без рекламы и без ссылок на магазин дополнений.
pref("browser.topsites.useRemoteSetting", false);
pref("browser.newtabpage.activity-stream.default.sites", "https://ru.wikipedia.org/,https://www.youtube.com/,https://www.openstreetmap.org/");
