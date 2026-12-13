// Windows integration smoke test for the committed UI bundle. All native calls are mocked.
import { createRequire } from "node:module";
import assert from "node:assert/strict";
const { chromium } = createRequire(new URL("../apps/desktop/ui/package.json", import.meta.url))(
  "playwright-core",
);
const browser = await chromium.launch({ channel: "msedge", headless: true });
async function scenario(vertical, exercise) {
  const p = await browser.newPage({ viewport: { width: 1140, height: 780 } });
  p.setDefaultTimeout(3000);
  const errors = [];
  p.on("pageerror", (e) => errors.push(e.message));
  p.on("console", (msg) => {
    if (msg.type() === "error") console.log(msg.text().slice(0, 150));
  });
  await p.addInitScript(
    ({ vertical, exercise }) => {
      window.spell = [];
      window.keyListeners = 0;
      const listen = window.addEventListener;
      window.addEventListener = function (type, ...args) {
        if (type === "keydown") window.keyListeners++;
        return listen.call(this, type, ...args);
      };
      localStorage.setItem(
        "atp.desktop.bar.prefs.v1",
        JSON.stringify({
          scheme: vertical ? "liquid" : "linear",
          pinned: true,
          harness: "codex",
          orientation: vertical ? "vertical" : "horizontal",
          edge: vertical ? "right" : "bottom",
        }),
      );
      window.sends = [];
      window.saved = [
        {
          workspace: "w",
          session: "claude_code-1",
          harness: "claude",
          space: "Design",
          title: "机械设计",
          starred: true,
          lastUsed: 0,
        },
      ];
      window.__TAURI__ = {
        core: {
          invoke: async (cmd, a = {}) => {
            const h = a.harness || "codex";
            switch (cmd) {
              case "quick_sessions":
                if (a.rows) window.saved = a.rows;
                return window.saved;
              case "build_turn_context_router":
                if (window.badRouter) return null;
                if (window.delayRouter) await new Promise((r) => setTimeout(r, 400));
                return { routerPath: "C:/mock/router.json", pickCount: a.picks.length };
              case "harness_get_active":
                return "codex";
              case "harness_load_catalog":
                window.catalogs = (window.catalogs || 0) + 1;
                if (exercise === "scale" && h === "antigravity") throw Error("offline");
                if (window.missing) return { available: true, groups: [] };
                return {
                  available: true,
                  groups: [
                    {
                      workspaceId: "w",
                      label: "Design",
                      path: "C:/mock/" + h,
                      convs: [
                        { id: h + "-1", title: h === "codex" ? "ATP 开发" : "机械设计" },
                        { id: h + "-2", title: "同名对话" },
                        ...(exercise === "scale" && h === "codex"
                          ? Array.from({ length: 998 }, (_, i) => ({
                              id: "deep-" + i,
                              title: "历史项目" + (i + 3),
                            }))
                          : []),
                      ],
                    },
                  ],
                };
              case "harness_list_options":
                return {
                  connected: true,
                  models: [{ id: "model-" + h, label: h }],
                  modes: [{ id: "mode-" + h, label: h }],
                };
              case "harness_session_state":
                return {
                  sessionId: a.sessionId,
                  harness: h,
                  model: "model-" + h,
                  mode: "mode-" + h,
                  running: false,
                };
              case "harness_load_messages":
              case "harness_list_available":
                return [];
              case "harness_send_message":
                window.sends.push(a.payload);
                if (window.earlyError) {
                  window.__DSB_HARNESS_EVENT__({ ...a.payload, kind: "error", error: "EARLY_FAIL" });
                  await new Promise((r) => setTimeout(r, 80));
                }
                if (window.delay) await new Promise((r) => setTimeout(r, 350));
                if (window.fail) throw Error("mock fail");
                return true;
              case "quick_session_spell":
                window.spell.push(a.labels);
                return a.labels.map((label) =>
                  label.includes("历史项目1000") ? ["lishixiangmu", "lsxm"] : ["", ""],
                );
              case "bar_get_monitor_metrics":
                return null;
              default:
                return null;
            }
          },
        },
      };
    },
    { vertical, exercise },
  );
  await p.goto(new URL("../apps/desktop/src/bar-ui.html", import.meta.url).href + "?mode=desktop");
  const choose = p.locator('[aria-label^="切换对话"]'),
    draft = p.getByTestId("inline-capsule-composer"),
    panel = p.locator("[data-quick-sessions]");
  await p.waitForTimeout(500);

  if (exercise === "scale") {
    const wait = (ms) => p.waitForTimeout(ms);
    await choose.click();
    const search = panel.locator("input").first();
    await search.fill("历史项目");
    await wait(320);
    assert.equal(await p.evaluate(() => window.spell.length), 0);
    await search.fill("lsxm");
    await panel.getByText("历史项目1000", { exact: true }).waitFor();
    await wait(350);
    const count = await p.evaluate(() => window.spell.flat().length);
    assert.ok(count >= 998);
    assert.ok(await p.evaluate(() => window.spell.every((batch) => batch.length <= 256)));
    const listens = await p.evaluate(() => window.keyListeners);
    await search.fill("历史项目");
    await search.press("ArrowDown");
    await search.press("ArrowDown");
    await wait(70);
    assert.equal(await p.evaluate(() => window.keyListeners), listens);
    await search.fill("");
    await wait(80);
    await search.fill("lsxm");
    await panel.getByText("历史项目1000", { exact: true }).waitFor();
    await wait(400);
    assert.equal(await p.evaluate(() => window.spell.flat().length), count);
    await p.setViewportSize({ width: 360, height: 200 });
    await wait(150);
    const box = await panel.boundingBox();
    assert.ok(
      box.height > 60 && box.y >= 0 && box.y + box.height <= 200 && box.x >= 0 && box.x + box.width <= 360,
      JSON.stringify(box),
    );
    await p.keyboard.press("Escape");
    await p.setViewportSize({ width: 1440, height: 800 });
    await wait(200);
    await p.getByTitle(/点击展开 7 列/).click();
    await p.getByText(/加载更多对话/).waitFor();
    const rows = p.getByTestId("session-dispose-btn");
    assert.equal(await rows.count(), 50);
    await p.getByText(/加载更多对话/).evaluate((el) => (el.parentElement.parentElement.scrollTop = 100000));
    await wait(180);
    assert.equal(await rows.count(), 100);
    console.log(
      "1000 sessions, 50+50 DOM rows, cached pinyin, isolated failure, stable keys, small screen OK",
    );
  } else if (exercise === "routing") {
    const wait = (ms) => p.waitForTimeout(ms);
    await draft.fill("跨端草稿");
    await draft.press("Alt+ArrowDown");
    await panel.waitFor();
    await panel.getByTitle("收藏对话").first().click();
    await wait(100);
    assert.equal((await p.evaluate(() => window.saved)).length, 2);
    await p.keyboard.press("Escape");
    await wait(100);
    await choose.click();
    const pencil = panel.getByTitle("设置快捷名称").first();
    await pencil.locator("..").hover();
    await pencil.click();
    const alias = panel.locator('input[maxlength="40"]');
    await alias.fill("CANCEL_ALIAS");
    await alias.press("Escape");
    await alias.waitFor({ state: "hidden" });
    await pencil.locator("..").hover();
    await pencil.click();
    assert.equal(await alias.inputValue(), "");
    await alias.fill("SAVED_ALIAS");
    await alias.press("Enter");
    await p.waitForFunction(() => window.saved.some((s) => s.alias === "SAVED_ALIAS"));
    await p.keyboard.press("Escape");
    await wait(100);
    await p.evaluate(() => (window.catalogs = 0));
    await draft.press("Alt+1");
    await wait(150);
    assert.equal(await p.evaluate(() => window.catalogs), 1);
    assert.match(await choose.innerText(), /机械设计|SAVED_ALIAS/);
    await draft.press("Alt+0");
    await wait(120);
    assert.match(await choose.innerText(), /ATP/);
    assert.equal(await draft.textContent(), "跨端草稿");
    console.log("hotkeys and star OK");
    await p.evaluate(() => (window.fail = true));
    await draft.press("Enter");
    await wait(180);
    assert.equal(await draft.textContent(), "跨端草稿");
    assert.equal(await p.evaluate(() => document.activeElement.dataset.testid), "inline-capsule-composer");
    console.log("failed submit retained draft and focus");
    await p.evaluate(() => (window.fail = false));
    await choose.click();
    await panel.locator("input").first().fill("同名");
    await wait(300);

    const row = panel.locator("div[data-selected]").filter({ hasText: "Claude Code" }).first();
    await row.hover();
    await row.getByTitle(/切换并发送/).click();
    await wait(260);
    const sent = await p.evaluate(() => window.sends.at(-1));

    assert.equal(sent.sessionId, "claude_code-2");
    assert.equal(sent.prompt, "跨端草稿");
    assert.equal(sent.model, "model-claude_code");
    assert.equal(await draft.textContent(), "");
    assert.equal(await p.evaluate(() => window.saved.at(-1).session), "claude_code-2");
    console.log("direct target OK");
    await p.evaluate(() => {
      const { turnId, harness } = window.sends.at(-1);
      window.__DSB_HARNESS_EVENT__({ turnId, harness, kind: "completed", text: "done" });
    });
    await wait(100);
    await draft.fill("cancel me");
    await p.evaluate(() => (window.delay = true));
    await draft.press("Enter");
    await wait(100);
    await p.locator('button[aria-label*="停止"],button[title*="停止"]').first().click();
    await wait(450);
    assert.equal(await draft.textContent(), "cancel me");
    console.log("cancel OK");
  } else if (exercise === "background") {
    const wait = (ms) => p.waitForTimeout(ms);
    await p.evaluate(() => (window.earlyError = true));
    await draft.fill("early message");
    await draft.press("Enter");
    await wait(250);
    assert.equal(await draft.textContent(), "");
    assert.match(await p.locator("body").innerText(), /early message/);
    assert.match(await p.locator("body").innerText(), /EARLY_FAIL/);
    await p.evaluate(() => {
      window.sends = [];
      window.earlyError = false;
    });
    await draft.fill("coding");
    await draft.press("Enter");
    await wait(150);
    await choose.click();
    await panel.getByTitle("运行中").first().waitFor();
    assert.ok(await panel.locator(".animate-pulse").count());
    await panel.getByText("机械设计", { exact: true }).first().click();
    await wait(150);
    assert.match(await choose.innerText(), /机械设计/);
    await draft.fill("design");
    await draft.press("Enter");
    await wait(200);
    console.log("targets", await p.evaluate(() => window.sends.map((s) => s.sessionId)));
    await p.evaluate(() => {
      const emit = (i, text, kind = "delta") => {
        const { turnId, harness } = window.sends[i];
        window.__DSB_HARNESS_EVENT__({ turnId, harness, kind, text });
      };
      emit(0, "only-codex");
      emit(1, "only-claude");
      emit(0, "", "completed");
    });
    await wait(150);
    const first = await p.locator("body").innerText();
    assert.match(first, /only-claude/);
    assert.doesNotMatch(first, /only-codex/);
    await choose.click();
    await panel.getByText("ATP 开发", { exact: true }).first().click();
    await wait(200);
    const second = await p.locator("body").innerText();
    assert.match(second, /only-codex/);
    assert.doesNotMatch(second, /only-claude/);
    await draft.press("Alt+0");
    await wait(150);
    assert.match(await p.locator("body").innerText(), /only-claude/);
    console.log("background isolated and restored");
  } else {
    await draft.fill("retain me");
    await p.evaluate(() => {
      window.missing = true;
      window.__ATP_LIFECYCLE__({
        action: "pick-captured",
        payload: { title: "button", id: "pick-a", promptText: "demo" },
      });
    });
    await p.waitForTimeout(180);
    await choose.click();
    await panel.getByText("机械设计", { exact: true }).first().click();
    await panel.getByText(/该工作区中未找到/).waitFor();
    assert.match(await choose.innerText(), /ATP/);
    await p.keyboard.press("Escape");
    await p.evaluate(() => {
      window.missing = false;
      window.badRouter = true;
    });
    await draft.press("Enter");
    await p.waitForTimeout(150);
    assert.equal(await p.evaluate(() => window.sends.length), 0);
    assert.match(await draft.textContent(), /retain me/);
    await p.getByTestId("pick-capsule-remove-1").waitFor();
    await p.evaluate(() => {
      window.badRouter = false;
      window.delayRouter = true;
    });
    await draft.press("Enter");
    await p.locator('button[aria-label*="停止"],button[title*="停止"]').first().click();
    await p.waitForTimeout(480);
    assert.equal(await p.evaluate(() => window.sends.length), 0);
    assert.match(await draft.textContent(), /retain me/);
    await p.getByTestId("pick-capsule-remove-1").waitFor();
    console.log("missing target and cancellation during context packaging OK");
  }
  assert.deepEqual(errors, []);
  await p.close();
}
try {
  await Promise.all([
    scenario(false, "scale"),
    scenario(false, "routing"),
    scenario(true, "routing"),
    scenario(true, "background"),
    scenario(true, "packaging"),
  ]);
} finally {
  await browser.close();
}
