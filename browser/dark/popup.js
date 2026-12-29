const less = document.getElementById("less");
less.addEventListener("change", async () => show(await browser.runtime.sendMessage({ less: less.checked })));

function show({ dark, site, siteDark, less: calm }) {
  less.checked = calm;
  document.querySelector(`#all input[value="${dark ? 1 : ""}"]`).checked = true;
  const group = document.getElementById("site");
  group.hidden = !site;
  group.dataset.site = site;
  group.querySelector("legend").textContent = `Только ${site}`;
  group.querySelector(`input[value="${siteDark ? 1 : ""}"]`).checked = true;
}

for (const group of document.querySelectorAll("fieldset")) {
  group.addEventListener("change", async ({ target }) => {
    show(await browser.runtime.sendMessage({ site: group.dataset.site ?? "", dark: target.value === "1" }));
  });
}
browser.runtime.sendMessage({}).then(show);
