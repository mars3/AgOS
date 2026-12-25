// Состояние: общий вид и сайты, для которых человек выбрал другой.
// { dark: true, sites: { "example.com": false } }
const state = { dark: true, sites: {} };
const FILES = [{ file: "engine.js" }, { file: "page.js" }];
let registered = null;
let queue = Promise.resolve();

function hostOf(url) {
  try {
    const { protocol, hostname } = new URL(url);
    return protocol === "http:" || protocol === "https:" ? hostname : "";
  } catch {
    return "";
  }
}

const isDark = url => state.sites[hostOf(url)] ?? state.dark;
// Служебные страницы браузера оформлены сами и всегда тёмные.
const isPage = url => /^(https?|file):/.test(url);
const schemeFor = url => (isPage(url) && !isDark(url) ? "light" : "dark");
const patterns = dark =>
  Object.keys(state.sites)
    .filter(host => state.sites[host] === dark && !host.startsWith("["))
    .map(host => `*://${host}/*`);

// Скрипт подключается заранее, только туда, где он нужен: страница не мигает белым.
async function register() {
  registered?.unregister();
  registered = null;
  const matches = state.dark ? ["<all_urls>"] : patterns(true);
  if (matches.length) {
    registered = await browser.contentScripts.register({
      matches,
      ...(state.dark && patterns(false).length ? { excludeMatches: patterns(false) } : {}),
      js: FILES,
      allFrames: true,
      matchAboutBlank: true,
      runAt: "document_start",
    });
  }
}

// Вкладку могли закрыть, пока шёл вызов.
const askFor = (tabId, url) => browser.pageScheme.set(tabId, schemeFor(url)).catch(console.warn);

async function updateTab(tab) {
  const url = tab.url ?? "";
  await askFor(tab.id, url);
  if (!isPage(url)) {
    return;
  }
  const dark = isDark(url);
  try {
    const loaded = await browser.tabs.executeScript(tab.id, {
      code: "typeof agosDark === 'function'", allFrames: true, matchAboutBlank: true, runAt: "document_start",
    });
    if (dark && loaded.includes(false)) {
      for (const script of FILES) {
        await browser.tabs.executeScript(tab.id, { ...script, allFrames: true, matchAboutBlank: true, runAt: "document_start" });
      }
    }
    await browser.tabs.executeScript(tab.id, {
      code: `typeof agosDark === 'function' && agosDark(${dark})`, allFrames: true, matchAboutBlank: true, runAt: "document_start",
    });
  } catch {
    // Страница, куда дополнениям нельзя, или вкладка уже закрыта.
  }
}

function showButton() {
  browser.browserAction.setIcon({ path: state.dark ? "on.svg" : "off.svg" });
  browser.browserAction.setTitle({ title: state.dark ? "Сайты открываются тёмными" : "Сайты открываются как обычно" });
}

function apply() {
  queue = queue.then(async () => {
    showButton();
    await register();
    await Promise.all((await browser.tabs.query({})).map(updateTab));
  }).catch(console.error);
  return queue;
}

async function choose(site, dark) {
  if (!site) {
    state.dark = dark;
  } else if (dark === state.dark) {
    delete state.sites[site];
  } else {
    state.sites[site] = dark;
  }
  await browser.storage.local.set(state);
  await apply();
}

// Стили и картинки с чужих адресов, которые нужны, чтобы пересчитать цвета.
// Только они: страница не должна прочитать через нас что-то ещё.
async function load(url) {
  if (!/^https?:/.test(url)) {
    throw new Error("не тот адрес");
  }
  const response = await fetch(url, { credentials: "omit", cache: "force-cache", referrerPolicy: "no-referrer" });
  const type = response.headers.get("content-type") ?? "";
  if (!response.ok || !/^\s*(text\/css|image\/)/i.test(type)) {
    throw new Error("не стиль и не картинка");
  }
  return response.blob();
}

const ready = browser.storage.local.get(state).then(saved => {
  Object.assign(state, saved);
  return apply();
});

browser.runtime.onMessage.addListener(async message => {
  await ready;
  if (message.load) {
    return load(message.load);
  }
  if ("dark" in message) {
    await choose(message.site, message.dark);
  }
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  const site = hostOf(tab?.url);
  return { dark: state.dark, site, siteDark: isDark(tab?.url) };
});
browser.commands.onCommand.addListener(() => ready.then(() => choose("", !state.dark)));

for (const event of ["onBeforeNavigate", "onCommitted"]) {
  browser.webNavigation[event].addListener(({ tabId, frameId, url }) => {
    if (frameId === 0) {
      askFor(tabId, url);
    }
  });
}
browser.tabs.onCreated.addListener(tab => askFor(tab.id, tab.url ?? ""));
