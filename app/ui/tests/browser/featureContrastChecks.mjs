import assert from "node:assert/strict";

function contrast(left, right) {
  const luminance = value => value.match(/[\d.]+/g).slice(0, 3).map(Number).map(number => {
    const channel = number / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  }).reduce((sum, value, index) => sum + value * [0.2126, 0.7152, 0.0722][index], 0);
  const a = luminance(left), b = luminance(right);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

// Run against the actual App with a closed settings dialog and synthetic native
// history rows in BOTH directions. Each direction must contain a collapsed quote
// rendered by RichText, a concealed attachment rendered by AttachmentSummary, and
// an enabled message action. The caller owns fixture preparation and restores
// original message rows after this helper; this helper never fabricates DOM.
// setPreferences updates the fixture's authoritative preference document and
// emits its real App preferences event. getPreferences returns the full actual
// preference value. Neither callback may modify CSS/DOM directly.
export async function checkFeatureContrast({ page, setPreferences, getPreferences }) {
  // Read the actual fixture document, including nullable default overrides. CSS
  // values alone would lose the difference between null and an explicit colour.
  const original = structuredClone(await getPreferences());
  try {
    for (const [theme, fill, accent] of [["dark", "#ffffff", "#ffffff"], ["light", "#000000", "#000000"]]) {
      await setPreferences({ theme, accent, incomingBubble: fill, outgoingBubble: fill });
      await page.waitForFunction(({ theme, fill, accent }) => {
        const style = getComputedStyle(document.documentElement);
        return document.documentElement.dataset.theme === theme
          && style.getPropertyValue("--bubble-in").trim() === fill
          && style.getPropertyValue("--bubble-out").trim() === fill
          && style.getPropertyValue("--accent").trim() === accent;
      }, { theme, fill, accent });
      for (const direction of ["in", "out"]) {
        const bubble = page.locator(`.thread-bubble-${direction}`).filter({ has: page.locator(".thread-quote > summary") }).first();
        const summary = bubble.locator(".thread-quote > summary").first();
        await summary.waitFor({ state: "visible" });
        const text = await summary.evaluate(element => {
          const bubble = element.closest(".thread-bubble"), style = getComputedStyle(element);
          return { fill: getComputedStyle(bubble).backgroundColor, ink: style.color,
            after: getComputedStyle(element, "::after").color, label: element.getAttribute("aria-label") };
        });
        assert.ok(text.label?.length, "actual translated disclosure label is present");
        assert.ok(contrast(text.fill, text.ink) >= 4.5, `${theme}/${direction}: quote disclosure text follows actual bubble fill`);
        assert.ok(contrast(text.fill, text.after) >= 4.5, `${theme}/${direction}: visible ::after label follows actual bubble fill`);
        const concealed = bubble.locator(".thread-attachment-reveal").first();
        await concealed.waitFor({ state: "visible" });
        const action = bubble.locator(".thread-message-actions button:enabled").first();
        await action.waitFor({ state: "visible" });
        // Include the native summary control and both formerly raw-accent
        // selectors. A keyboard event establishes :focus-visible modality;
        // focus itself must neither expand a quote nor reveal private details.
        for (const target of [summary, concealed, action]) {
          await page.keyboard.press("Tab");
          await target.focus();
          const focus = await target.evaluate(element => {
            const style = getComputedStyle(element);
            return { visible: element.matches(":focus-visible"), active: element === document.activeElement,
              fill: getComputedStyle(element.closest(".thread-bubble")).backgroundColor,
              colour: style.outlineColor, width: Number.parseFloat(style.outlineWidth),
              offset: Number.parseFloat(style.outlineOffset), style: style.outlineStyle };
          });
          assert.equal(focus.active, true, "actual keyboard control receives focus");
          assert.equal(focus.visible, true, "keyboard focus is visibly styled");
          assert.ok(focus.width >= 2 && focus.offset >= 2 && focus.style === "solid", "focus remains outside the control against the tested bubble fill");
          assert.ok(contrast(focus.fill, focus.colour) >= 4.5, `${theme}/${direction}: keyboard focus contrasts with actual fill`);
        }
        assert.equal(await summary.evaluate(element => element.closest("details").open), false, "focusing does not reveal quoted content");
        assert.equal(await concealed.count(), 1, "focusing does not reveal attachment details");
      }
    }
  } finally {
    await setPreferences(original);
  }
}
