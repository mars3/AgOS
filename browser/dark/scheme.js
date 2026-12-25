/* globals ExtensionAPI */
// Какую тему просить у сайта, у которого есть и светлая, и тёмная. В обычном
// WebExtension это настройка на весь браузер, а нам нужна своя для каждой вкладки.
this.pageScheme = class extends ExtensionAPI {
  getAPI({ extension }) {
    return {
      pageScheme: {
        async set(tabId, scheme) {
          const { browsingContext } = extension.tabManager.get(tabId).browser;
          if (browsingContext) {
            browsingContext.prefersColorSchemeOverride = scheme;
          }
        },
      },
    };
  }
};
