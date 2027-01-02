// SPDX-License-Identifier: MPL-2.0

(() => {
    if (self !== top || location.origin !== "https://x.com") return;

    const css = `
        [data-testid="placementTracking"]:has(article[data-testid="tweet"] [data-testid="promotedIndicator"]) {
            display: none !important;
        }
    `;

    // The selector also applies to timeline rows X adds after navigation or scrolling.
    if (typeof CSSStyleSheet.prototype.replaceSync === "function" && "adoptedStyleSheets" in document) {
        const stylesheet = new CSSStyleSheet();
        stylesheet.replaceSync(css);
        document.adoptedStyleSheets = [...document.adoptedStyleSheets, stylesheet];
    } else {
        const install = () => {
            const style = document.createElement("style");
            style.textContent = css;
            (document.head || document.documentElement).append(style);
        };
        if (document.documentElement) install();
        else document.addEventListener("DOMContentLoaded", install, { once: true });
    }
})();
