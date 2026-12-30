// SPDX-License-Identifier: Apache-2.0
"use strict";

/* 1. Responsive Site Navigation (inline vs. native popover + local zero-CDN fallback) */
function initSiteNav() {
  const header = document.querySelector(".site-header");
  const inner = header?.querySelector(".header-inner");
  const menu = document.getElementById("site-menu");
  const menuBtn = header?.querySelector(".menu-button");
  if (!header || !inner || !menu) return;

  const hasNativePopover = Object.hasOwn(HTMLElement.prototype, "popover");
  let lastMeasuredWidth = 0;

  function isMenuOpen() {
    if (hasNativePopover && typeof menu.matches === "function") {
      try {
        if (menu.matches(":popover-open")) return true;
      } catch {
        // Fallback below.
      }
    }
    return menu.classList.contains(":popover-open");
  }

  function closeMenu() {
    if (hasNativePopover && typeof menu.hidePopover === "function" && isMenuOpen()) {
      try {
        menu.hidePopover();
      } catch {
        // Ignore concurrent state transition.
      }
    }
    menu.classList.remove(":popover-open");
    if (menuBtn) menuBtn.setAttribute("aria-expanded", "false");
  }

  function openMenu() {
    if (hasNativePopover && typeof menu.showPopover === "function") {
      try {
        menu.showPopover();
      } catch {
        // Ignore concurrent state transition.
      }
    } else {
      menu.classList.add(":popover-open");
    }
    if (menuBtn) menuBtn.setAttribute("aria-expanded", "true");
  }

  function syncLayout(force = false) {
    const isCurrentlyWide = header.classList.contains("is-wide");
    const currentWidth = header.getBoundingClientRect().width;
    if (!force && !isCurrentlyWide && currentWidth <= lastMeasuredWidth && lastMeasuredWidth > 0) {
      return;
    }

    const wasOpen = !isCurrentlyWide && isMenuOpen();
    header.classList.add("is-measuring", "is-wide");
    const fits = inner.scrollWidth <= inner.clientWidth;
    lastMeasuredWidth = currentWidth;

    if (fits) {
      menu.removeAttribute("popover");
      menu.classList.remove(":popover-open");
      if (menuBtn) menuBtn.setAttribute("aria-expanded", "false");
    } else {
      header.classList.remove("is-wide");
      menu.setAttribute("popover", "auto");
      if (wasOpen) {
        openMenu();
      } else if (menuBtn) {
        menuBtn.setAttribute("aria-expanded", String(isMenuOpen()));
      }
    }

    requestAnimationFrame(() => {
      header.classList.remove("is-measuring");
    });
  }

  if (typeof ResizeObserver === "function") {
    const observer = new ResizeObserver(() => syncLayout());
    observer.observe(header);
    observer.observe(menu);
  }
  syncLayout(true);
  header.classList.add("nav-ready");

  if (hasNativePopover) {
    menu.addEventListener("beforetoggle", (event) => {
      if (!header.classList.contains("is-wide") && menuBtn) {
        menuBtn.setAttribute("aria-expanded", String(event.newState === "open"));
      }
    });
    menu.addEventListener("toggle", (event) => {
      if (!header.classList.contains("is-wide") && menuBtn) {
        const open = typeof event.newState === "string" ? event.newState === "open" : isMenuOpen();
        menuBtn.setAttribute("aria-expanded", String(open));
      }
    });
  } else if (menuBtn) {
    menuBtn.addEventListener("click", (event) => {
      event.preventDefault();
      if (isMenuOpen()) closeMenu();
      else openMenu();
    });
    document.addEventListener("click", (event) => {
      if (!isMenuOpen()) return;
      if (event.target instanceof Node && !menu.contains(event.target) && !menuBtn.contains(event.target)) {
        closeMenu();
      }
    });
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && isMenuOpen()) {
        closeMenu();
        menuBtn.focus();
      }
    });
  }

  menu.addEventListener("click", (event) => {
    const link = event.target instanceof Element ? event.target.closest("a") : null;
    if (link && !header.classList.contains("is-wide")) {
      closeMenu();
    }
  });
}

/* 2. Two-State System-Aware Color Scheme Toggle */
function initThemeToggle() {
  const toggle = document.getElementById("theme-toggle");
  const meta = document.querySelector('meta[name="color-scheme"]');
  if (!toggle || !meta) return;

  const systemDark = window.matchMedia("(prefers-color-scheme: dark)");

  function getRenderedScheme() {
    const content = meta.getAttribute("content");
    if (content === "light" || content === "dark") return content;
    return systemDark.matches ? "dark" : "light";
  }

  function applyStored(value) {
    meta.setAttribute("content", value === "light" || value === "dark" ? value : "light dark");
  }

  toggle.addEventListener("click", () => {
    const current = getRenderedScheme();
    const target = current === "dark" ? "light" : "dark";
    const sys = systemDark.matches ? "dark" : "light";

    if (target === sys) {
      try {
        localStorage.removeItem("color-scheme");
      } catch {
        // Ignore storage errors.
      }
      applyStored(null);
    } else {
      try {
        localStorage.setItem("color-scheme", target);
      } catch {
        // Ignore storage errors.
      }
      applyStored(target);
    }
  });

  window.addEventListener("storage", (event) => {
    if (event.key === "color-scheme") {
      applyStored(event.newValue);
    }
  });
}

/* 3. Accessible Tabbed Interfaces (focusgroup + keyboard fallback + hidden="until-found") */
function initTabContainer(container) {
  const tablist = container.querySelector('[focusgroup^="tablist"], [role="tablist"]');
  if (!tablist) return;
  const tabs = Array.from(tablist.querySelectorAll("button"));
  const panels = Array.from(container.querySelectorAll('[role="tabpanel"]'));
  if (tabs.length === 0 || panels.length === 0) return;

  tablist.setAttribute("role", "tablist");
  for (const tab of tabs) {
    tab.setAttribute("role", "tab");
  }

  function panelForTab(tab) {
    return panels.find((p) => p.getAttribute("aria-labelledby") === tab.id);
  }

  function selectTab(selected, moveFocus = false) {
    for (const tab of tabs) {
      const active = tab === selected;
      tab.setAttribute("aria-selected", String(active));
      if (active) {
        tab.setAttribute("focusgroupstart", "");
        tab.tabIndex = 0;
        if (typeof tab.scrollIntoView === "function") {
          tab.scrollIntoView({ block: "nearest", inline: "nearest" });
        }
      } else {
        tab.removeAttribute("focusgroupstart");
        tab.tabIndex = -1;
      }

      const panel = panelForTab(tab);
      if (panel) {
        if (active) {
          panel.removeAttribute("hidden");
          panel.setAttribute("tabindex", "0");
        } else {
          panel.setAttribute("hidden", "until-found");
          panel.removeAttribute("tabindex");
        }
      }
    }
    if (moveFocus) selected.focus();
  }

  for (const tab of tabs) {
    tab.addEventListener("click", () => selectTab(tab, false));
    tab.addEventListener("focus", () => {
      if (tab.getAttribute("aria-selected") !== "true") {
        selectTab(tab, false);
      }
    });
    tab.addEventListener("keydown", (event) => {
      const idx = tabs.indexOf(tab);
      let nextIdx = -1;
      if (event.key === "ArrowRight") nextIdx = (idx + 1) % tabs.length;
      else if (event.key === "ArrowLeft") nextIdx = (idx - 1 + tabs.length) % tabs.length;
      else if (event.key === "Home") nextIdx = 0;
      else if (event.key === "End") nextIdx = tabs.length - 1;
      if (nextIdx >= 0) {
        event.preventDefault();
        selectTab(tabs[nextIdx], true);
      }
    });
  }

  for (const panel of panels) {
    panel.addEventListener("beforematch", () => {
      const tab = tabs.find((t) => t.id === panel.getAttribute("aria-labelledby"));
      if (tab) selectTab(tab, false);
    });
  }

  const initial = tabs.find((t) => t.getAttribute("aria-selected") === "true") || tabs[0];
  selectTab(initial, false);
}

/* 4. Clipboard Copy Buttons */
function initCopyButtons() {
  const statusRegion = document.getElementById("copy-status");
  for (const btn of document.querySelectorAll("[data-copy-target]")) {
    const targetId = btn.getAttribute("data-copy-target");
    const labelEl = btn.querySelector(".copy-label");
    const originalLabel = labelEl ? labelEl.textContent : "Copy";

    btn.addEventListener("click", async () => {
      const target = targetId ? document.getElementById(targetId) : null;
      if (!target) return;
      const text = (target.textContent || "").trim();
      let copied = false;
      try {
        if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
          await navigator.clipboard.writeText(text);
          copied = true;
        }
      } catch {
        copied = false;
      }
      if (labelEl) {
        labelEl.textContent = copied ? "Copied" : "Select & copy";
      }
      btn.setAttribute("data-copied", copied ? "true" : "false");
      if (statusRegion) {
        statusRegion.textContent = copied ? "Command copied to clipboard." : "Clipboard unavailable; copy manually.";
      }
      setTimeout(() => {
        if (labelEl) labelEl.textContent = originalLabel;
        btn.removeAttribute("data-copied");
      }, 1800);
    });
  }
}

/* 5. Zoomable Benchmark Calibration Plates via Native <dialog> */
function initChartZoom() {
  const dialog = document.getElementById("chart-lightbox");
  const titleEl = document.getElementById("chart-lightbox-title");
  const stage = document.getElementById("chart-lightbox-stage");
  if (!(dialog instanceof HTMLDialogElement) || !titleEl || !stage) return;

  if (!("closedBy" in HTMLDialogElement.prototype)) {
    const isOutside = (event) => {
      const rect = dialog.getBoundingClientRect();
      return (
        event.clientX < rect.left ||
        event.clientX > rect.right ||
        event.clientY < rect.top ||
        event.clientY > rect.bottom
      );
    };
    let pressedOutside = false;
    dialog.addEventListener("pointerdown", (event) => {
      pressedOutside = isOutside(event);
    });
    dialog.addEventListener("pointerup", (event) => {
      if (pressedOutside && isOutside(event)) dialog.close();
      pressedOutside = false;
    });
  }

  dialog.addEventListener("close", () => {
    stage.replaceChildren();
    dialog.returnValue = "";
  });

  function openPlate(figure) {
    const plateTitle = figure.querySelector(".plate-title")?.textContent?.trim() || "Benchmark Chart";
    const list = figure.querySelector(".chart-list");
    const note = figure.querySelector(".plate-note");
    if (!list) return;

    titleEl.textContent = plateTitle;
    const clonedList = list.cloneNode(true);
    clonedList.classList.add("chart-list-expanded");
    const items = [clonedList];
    if (note) items.push(note.cloneNode(true));
    stage.replaceChildren(...items);
    dialog.showModal();
  }

  for (const btn of document.querySelectorAll(".chart-zoom-btn")) {
    btn.addEventListener("click", () => {
      const targetId = btn.getAttribute("data-zoom-target");
      const figure = targetId ? document.getElementById(targetId) : btn.closest("figure");
      if (figure) openPlate(figure);
    });
  }
}

/* 6. Responsive Table Column Label Injection */
function initTableLabels() {
  for (const table of document.querySelectorAll(".data-table")) {
    const headers = Array.from(table.querySelectorAll("thead th")).map((th) => th.textContent.trim());
    headers.forEach((label, index) => {
      table.style.setProperty(`--label-${index + 1}`, JSON.stringify(label));
    });
  }
}

initSiteNav();
initThemeToggle();
for (const container of document.querySelectorAll(".tabs")) {
  initTabContainer(container);
}
initCopyButtons();
initChartZoom();
initTableLabels();
