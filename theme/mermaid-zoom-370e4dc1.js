(() => {
    "use strict";

    const diagrams = document.querySelectorAll("pre.mermaid");
    if (diagrams.length === 0) {
        return;
    }

    const SVG_NS = "http://www.w3.org/2000/svg";

    function createSvgIcon(pathData, size) {
        const icon = document.createElementNS(SVG_NS, "svg");
        icon.setAttribute("aria-hidden", "true");
        icon.setAttribute("width", String(size));
        icon.setAttribute("height", String(size));
        icon.setAttribute("viewBox", "0 0 24 24");
        icon.setAttribute("fill", "none");
        icon.setAttribute("stroke", "currentColor");
        icon.setAttribute("stroke-width", "2");
        icon.setAttribute("stroke-linecap", "round");
        icon.setAttribute("stroke-linejoin", "round");

        for (const d of pathData) {
            const path = document.createElementNS(SVG_NS, "path");
            path.setAttribute("d", d);
            icon.appendChild(path);
        }
        return icon;
    }

    function createLightbox() {
        const dialog = document.createElement("dialog");
        dialog.className = "mermaid-lightbox";
        dialog.setAttribute("closedby", "any");
        dialog.setAttribute("aria-labelledby", "mermaid-lightbox-title");

        const header = document.createElement("div");
        header.className = "mermaid-lightbox-header";

        const title = document.createElement("span");
        title.id = "mermaid-lightbox-title";
        title.className = "mermaid-lightbox-title";
        title.textContent = "Expanded diagram";

        const form = document.createElement("form");
        form.method = "dialog";
        form.className = "mermaid-lightbox-form";

        const closeBtn = document.createElement("button");
        closeBtn.type = "submit";
        closeBtn.className = "mermaid-lightbox-close";
        closeBtn.autofocus = true;
        closeBtn.setAttribute("aria-label", "Close expanded diagram");
        closeBtn.appendChild(createSvgIcon(["M18 6 6 18", "M6 6l12 12"], 18));
        const closeLabel = document.createElement("span");
        closeLabel.textContent = "Close";
        closeBtn.appendChild(closeLabel);

        form.appendChild(closeBtn);
        header.appendChild(title);
        header.appendChild(form);

        const stage = document.createElement("div");
        stage.className = "mermaid-lightbox-stage";
        stage.tabIndex = 0;
        stage.setAttribute("role", "region");
        stage.setAttribute("aria-label", "Expanded diagram");

        dialog.appendChild(header);
        dialog.appendChild(stage);
        document.body.appendChild(dialog);

        // Keep keystrokes and form submit inside the modal dialog so mdBook's
        // global document listeners (searcher.js / book.js) cannot preventDefault()
        // Escape, cancel <form method="dialog">, or trigger shortcuts behind it.
        form.addEventListener("submit", (e) => {
            e.stopPropagation();
        });
        dialog.addEventListener("keydown", (e) => {
            e.stopPropagation();
        });

        // Safari / legacy fallback for declarative closedby="any" light dismiss
        if (!("closedBy" in HTMLDialogElement.prototype)) {
            const isOutside = (e) => {
                const r = dialog.getBoundingClientRect();
                return (
                    e.clientX < r.left ||
                    e.clientX > r.right ||
                    e.clientY < r.top ||
                    e.clientY > r.bottom
                );
            };
            let pressedOutside = false;
            dialog.addEventListener("pointerdown", (e) => {
                pressedOutside = isOutside(e);
            });
            dialog.addEventListener("pointerup", (e) => {
                if (pressedOutside && isOutside(e)) {
                    dialog.close();
                }
                pressedOutside = false;
            });
        }

        dialog.addEventListener("close", () => {
            stage.replaceChildren();
            dialog.returnValue = "";
        });

        return { dialog, title, stage };
    }

    function findNearestHeadingTitle(pre) {
        let cursor = pre.previousElementSibling;
        while (cursor) {
            if (cursor.tagName === "H2" || cursor.tagName === "H3") {
                const text = cursor.textContent.trim();
                if (text) {
                    return `${text} \u2014 Expanded diagram`;
                }
            }
            cursor = cursor.previousElementSibling;
        }
        return "Expanded diagram";
    }

    function cloneSvgWithUniqueIds(svg) {
        const cloned = svg.cloneNode(true);
        const replacements = [];

        if (cloned.id) {
            replacements.push([cloned.id, `${cloned.id}-lightbox`]);
        }
        for (const el of cloned.querySelectorAll("[id]")) {
            const existing = el.id;
            if (existing && !replacements.some(([oldId]) => oldId === existing)) {
                replacements.push([existing, `${existing}-lightbox`]);
            }
        }

        if (replacements.length > 0) {
            // Rewrite longest IDs first so prefix replacements do not collide with substrings.
            replacements.sort((a, b) => b[0].length - a[0].length);
            const rewrite = (value) => {
                let next = value;
                for (const [oldId, newId] of replacements) {
                    if (next.includes(oldId)) {
                        next = next.replaceAll(oldId, newId);
                    }
                }
                return next;
            };

            const allElements = [cloned, ...cloned.querySelectorAll("*")];
            for (const el of allElements) {
                for (const attr of el.attributes) {
                    const updated = rewrite(attr.value);
                    if (updated !== attr.value) {
                        attr.value = updated;
                    }
                }
                if (el.tagName && el.tagName.toLowerCase() === "style" && el.textContent) {
                    el.textContent = rewrite(el.textContent);
                }
            }
        }

        return cloned;
    }

    const lightbox = createLightbox();

    function openDiagram(pre, titleText) {
        const svg = pre.querySelector("svg");
        if (!svg) {
            return;
        }

        const vb = svg.viewBox && svg.viewBox.baseVal;
        const naturalWidth =
            vb && vb.width > 0 ? vb.width : svg.getBoundingClientRect().width || 1100;
        const targetWidth = Math.max(Math.round(naturalWidth), 960);

        const cloned = cloneSvgWithUniqueIds(svg);
        cloned.removeAttribute("height");
        cloned.style.maxWidth = "none";
        cloned.style.width = `min(100%, ${targetWidth}px)`;
        cloned.style.minWidth = `${Math.min(targetWidth, 780)}px`;
        cloned.style.height = "auto";

        lightbox.title.textContent = titleText;
        lightbox.stage.replaceChildren(cloned);
        lightbox.dialog.showModal();
        lightbox.stage.scrollTop = 0;
        lightbox.stage.scrollLeft = 0;
    }

    for (const pre of diagrams) {
        if (!pre.parentNode) {
            continue;
        }

        const titleText = findNearestHeadingTitle(pre);

        const card = document.createElement("div");
        card.className = "mermaid-card";

        const toolbar = document.createElement("div");
        toolbar.className = "mermaid-card-toolbar";

        const zoomBtn = document.createElement("button");
        zoomBtn.type = "button";
        zoomBtn.className = "mermaid-zoom-btn";
        zoomBtn.setAttribute("aria-label", "Expand diagram");
        zoomBtn.appendChild(
            createSvgIcon(
                ["M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Z", "m21 21-4.3-4.3", "M11 8v6", "M8 11h6"],
                16
            )
        );
        const btnLabel = document.createElement("span");
        btnLabel.textContent = "Expand";
        zoomBtn.appendChild(btnLabel);

        toolbar.appendChild(zoomBtn);
        pre.parentNode.insertBefore(card, pre);
        card.appendChild(toolbar);
        card.appendChild(pre);

        zoomBtn.addEventListener("click", () => {
            openDiagram(pre, titleText);
        });

        pre.addEventListener("click", () => {
            if (window.getSelection && window.getSelection().toString().length > 0) {
                return;
            }
            zoomBtn.focus({ preventScroll: true });
            openDiagram(pre, titleText);
        });
    }
})();
