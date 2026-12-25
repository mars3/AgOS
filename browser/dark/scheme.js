/* globals ExtensionAPI, ExtensionParent */
// Какую тему просить у сайта, у которого есть и светлая, и тёмная. В обычном
// WebExtension это настройка на весь браузер, а нам нужна своя для каждой вкладки.
this.pageScheme = class extends ExtensionAPI {
  getAPI() {
    const { tabTracker } = ExtensionParent.apiManager.global;
    return {
      pageScheme: {
        async set(tabId, scheme) {
          const context = tabTracker.getTab(tabId, null)?.linkedBrowser?.browsingContext;
          if (context) {
            context.prefersColorSchemeOverride = scheme;
          }
        },
      },
    };
  }
};
