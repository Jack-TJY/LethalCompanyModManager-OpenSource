// Optional Playwright installation, separate from the portable app and its build.
const { chromium } = require(process.env.PW_PATH || "playwright");
const assert = require("node:assert/strict");
async function main() {
  const { createServer } = await import("vite");
  const server = await createServer({
    server: { port: 0, host: "127.0.0.1", hmr: false },
  });
  await server.listen();
  let browser;
  try {
    browser = await chromium.launch({
      headless: true,
      executablePath: process.env.HEADLESS_EXE,
    });
    const page = await browser.newPage({
      viewport: { width: 360, height: 700 },
    });
    page.setDefaultTimeout(10000);
    const errors = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await page.addInitScript(() => {
      const listeners = {},
        callbacks = [];
      window.calls = [];
      window.queue = [];
      window.dispatch = (event) => listeners[event]?.({ payload: null });
      if (location.search === "?cold")
        queue.push({ namespace: "Mock", name: "Cold", version: "1.0.1" });
      const profile = { id: "Alpha", name: "默认", installed: false };
      const common = {
        name: "Fixture",
        namespace: "Local",
        bytes: 2500,
        sha256: "a".repeat(64),
        source: "thunderstore",
      };
      const entries = [
        { ...common, id: "a", version: "1.0.0", profiles: [profile] },
        { ...common, id: "b", version: "2.0.0", profiles: [] },
      ];
      window.__TAURI_INTERNALS__ = {
        transformCallback: (fn) => callbacks.push(fn) - 1,
        invoke: async (cmd, arg) => {
          window.calls.push({ cmd, arg });
          switch (cmd) {
            case "plugin:event|listen":
              listeners[arg.event] = callbacks[arg.handler];
              return arg.handler;
            case "profile_list":
              if (location.search === "?cold")
                await new Promise((resolve) => setTimeout(resolve, 100));
              return [profile];
            case "profile_mods":
            case "profile_mod_settings_scan":
              return [];
            case "game_detect":
              return null;
            case "shared_library_list":
              return {
                entries: structuredClone(entries),
                canRemove: true,
                unknownBytes: 0,
                unknownArchives: 0,
              };
            case "shared_library_remove":
              if (arg.id !== "b") throw Error("wrong id");
              entries.pop();
              return;
            case "install_preview":
              if (arg.package.name === "Existing") {
                throw {
                  code: "DEPENDENCY_CONFLICT",
                  package: "Mock-Existing-1.1.0",
                  selectedVersion: "1.0.0",
                };
              }
              return {
                revision: "123",
                profileId: arg.profileId,
                installed: false,
                packages: [arg.package],
              };
            case "protocol_status":
              return {
                state: "other",
                handler: "Other App",
                canDisable: false,
              };
            case "protocol_take": {
              const val = queue.shift();
              if (val === "invalid") throw { code: "CATALOG_INVALID_LINK" };
              return val ?? null;
            }
            default:
              return null;
          }
        },
      };
    });
    await page.goto(server.resolvedUrls.local[0]);
    const button = (name) => page.getByRole("button", { name, exact: true });
    const click = async (name) => button(name).click();
    await click("共享模组库");
    await page.getByText("Fixture 1.0.0", { exact: true }).waitFor();
    assert.equal(await button("移除下载包").count(), 1);
    const search = page.getByRole("searchbox");
    await search.fill("默认");
    assert.equal(await button("移除下载包").count(), 0);
    await search.fill("");
    await page.getByLabel("仅看未引用").check();
    await click("安装到配置");
    await button("确认安装").waitFor();
    const preview = await page.evaluate(
      () => calls.find((x) => x.cmd === "install_preview").arg,
    );
    assert.equal(preview.libraryId, "b");
    assert.equal(preview.package.version, "2.0.0");
    await click("关闭");
    await click("移除下载包");
    await click("取消");
    assert.equal(
      await page.evaluate(() =>
        calls.some((x) => x.cmd === "shared_library_remove"),
      ),
      false,
    );
    await click("移除下载包");
    await page.evaluate(() => {
      queue.push(
        { namespace: "Mock", name: "First", version: "1.2.3" },
        "invalid",
        { namespace: "Mock", name: "Second", version: "1.3.4" },
      );
      dispatch("thunderstore-link-pending");
    });
    assert.equal(await page.locator("dialog[open]").count(), 1);
    await click("取消");
    await page.getByText("First", { exact: true }).first().waitFor();
    await button("确认安装").waitFor();
    assert.equal(await page.locator("dialog[open]").count(), 1);
    await click("关闭");
    await page.getByText("Second", { exact: true }).first().waitFor();
    await click("关闭");
    await page.getByText(/无法打开网页模组链接/).waitFor();
    assert.deepEqual(
      await page.evaluate(() =>
        calls
          .filter((x) => x.cmd === "install_preview")
          .map((x) => x.arg.package.version),
      ),
      ["2.0.0", "1.2.3", "1.3.4"],
    );
    await click("游戏设置");
    await page.getByText(/Other App/).waitFor();
    assert.equal(await button("启用网页唤起").count(), 0);
    assert.equal(await button("取消网页关联").count(), 0);
    await click("关闭游戏设置");
    await click("移除下载包");
    await click("确认移除");
    await page.getByText("没有符合筛选条件的下载包。").waitFor();
    await page.getByLabel("仅看未引用").uncheck();
    assert.equal(await button("安装到配置").count(), 1);
    assert.equal(
      await page.evaluate(
        () =>
          document.querySelector(".page-scroll:has(.library-row)").scrollWidth >
          document.querySelector(".page-scroll:has(.library-row)").clientWidth,
      ),
      false,
    );
    assert.equal(
      await page.evaluate(() =>
        calls.some((x) => x.cmd === "install_apply" || x.cmd === "game_launch"),
      ),
      false,
    );
    await page.goto(server.resolvedUrls.local[0] + "?cold");
    await button("确认安装").waitFor();
    const cold = await page.evaluate(
      () => calls.find((x) => x.cmd === "install_preview").arg,
    );
    assert.equal(cold.profileId, "Alpha");
    assert.equal(cold.package.version, "1.0.1");
    await click("关闭");
    await page.evaluate(() => {
      queue.push({ namespace: "Mock", name: "Existing", version: "1.1.0" });
      dispatch("thunderstore-link-pending");
    });
    await page.getByText(/当前配置已安装 Existing 1\.0\.0/).waitFor();
    assert.equal(await button("确认安装").count(), 0);
    await click("关闭");
    assert.equal(
      await page.evaluate(() =>
        calls.some(
          (x) =>
            x.cmd === "install_apply" ||
            x.cmd === "game_launch" ||
            x.cmd === "protocol_set_enabled",
        ),
      ),
      false,
    );
    assert.deepEqual(errors, []);
    console.log(
      "PASS headless UI, IPC mock, library selection and deletion, FIFO, invalid URI, modal exclusion, handler coexistence",
    );
  } finally {
    await browser?.close();
    await server.close();
  }
}
main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
