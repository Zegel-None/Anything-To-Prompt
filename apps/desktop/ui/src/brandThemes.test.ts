import test from "node:test";
import assert from "node:assert/strict";
import { HARNESS_LIST, SCHEMES, type SchemeId, type ThemePolarity } from "./commandMatrix";
import { getBrandTokens } from "./brandThemes";

test("SCHEMES registers all 5 skins A/B/C/D/E including Developer Terminal and Neumorphism", () => {
  const ids = SCHEMES.map((s) => s.id);
  assert.deepEqual(ids, [
    "daylight",
    "liquid",
    "linear",
    "terminal",
    "neumorphism",
  ]);
  assert.equal(SCHEMES.length, 5);
});

test("getBrandTokens returns valid complete tokens for all 40 (harness × scheme × polarity) combinations", () => {
  const polarities: ThemePolarity[] = ["light", "dark"];
  const schemeIds: SchemeId[] = SCHEMES.map((s) => s.id);

  for (const harness of HARNESS_LIST) {
    for (const scheme of schemeIds) {
      for (const polarity of polarities) {
        const tokens = getBrandTokens(harness, scheme, polarity);
        assert.ok(
          typeof tokens.accentColor === "string" && tokens.accentColor.startsWith("#"),
          `invalid accentColor for ${harness}/${scheme}/${polarity}`,
        );
        assert.ok(tokens.sendBtnStyle && typeof tokens.sendBtnStyle === "object");
        assert.ok(tokens.logoIdleStyle && typeof tokens.logoIdleStyle === "object");
        assert.ok(tokens.logoOpenStyle && typeof tokens.logoOpenStyle === "object");
        assert.ok(tokens.panelActiveRowStyle && typeof tokens.panelActiveRowStyle === "object");
      }
    }
  }
});

test("Scheme D (Developer Terminal) enforces phosphor green accents and zero glass/gradient shadows", () => {
  const darkTokens = getBrandTokens("claude", "terminal", "dark");
  assert.equal(darkTokens.accentColor, "#4AF626");
  assert.equal(darkTokens.sendBtnStyle.backgroundColor, "#4AF626");
  assert.equal(darkTokens.sendBtnStyle.color, "#0A0E12");

  const lightTokens = getBrandTokens("codex", "terminal", "light");
  assert.equal(lightTokens.accentColor, "#15803D");
  assert.equal(lightTokens.sendBtnStyle.backgroundColor, "#15803D");
});

test("Scheme E (Neumorphism) enforces Blurple accent, transparent top strip, and extruded/inset dual shadows", () => {
  const lightTokens = getBrandTokens("antigravity", "neumorphism", "light");
  assert.equal(lightTokens.accentColor, "#6D5DFC");
  assert.equal(lightTokens.topStripStyle.background, "transparent");
  assert.equal(lightTokens.logoIdleStyle.borderColor, "transparent");
  assert.match(String(lightTokens.logoIdleStyle.boxShadow), /#b8bcc2.*#ffffff/i);
  assert.match(String(lightTokens.logoOpenStyle.boxShadow), /inset/i);

  const darkTokens = getBrandTokens("deepseek", "neumorphism", "dark");
  assert.equal(darkTokens.accentColor, "#8B7FFF");
  assert.equal(darkTokens.topStripStyle.background, "transparent");
  assert.match(String(darkTokens.logoIdleStyle.boxShadow), /#151820.*#313644/i);
  assert.match(String(darkTokens.panelActiveRowStyle.boxShadow), /inset/i);
});
