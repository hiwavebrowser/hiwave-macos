// SPDX-License-Identifier: MPL-2.0
// Contains code contributed under MPL-2.0 by an outside contributor; see NOTICE.
(function() {
    if (window.__hiwaveContextMenu) {
        return;
    }

    // Skip injection on about:blank or empty pages
    if (!document.body || !document.head) {
        return;
    }

    // Inject CSS for context menu
    const style = document.createElement('style');
    style.textContent = `
        .hiwave-context-menu {
            position: fixed;
            z-index: 2147483647;
            background: linear-gradient(155deg, #0d1b36, #060e20);
            border: 1px solid rgba(148, 163, 184, 0.24);
            border-radius: 12px;
            box-shadow: 0 18px 44px rgba(0, 0, 0, 0.65), inset 0 1px 0 rgba(255, 255, 255, 0.07);
            padding: 6px;
            color: #f8fafc;
            display: flex;
            flex-direction: column;
            gap: 2px;
            min-width: 192px;
            font-family: -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI', Roboto, sans-serif;
            font-size: 13px;
            opacity: 0;
            visibility: hidden;
            pointer-events: none;
            transform: scale(0.96) translateY(-4px);
            transform-origin: top left;
            transition: opacity 0.14s ease, visibility 0.14s ease, transform 0.14s ease;
        }
        .hiwave-context-menu.visible {
            opacity: 1;
            visibility: visible;
            pointer-events: auto;
            transform: scale(1) translateY(0);
        }
        .hiwave-context-menu-item {
            background: transparent;
            border: none;
            border-radius: 7px;
            color: #cbd5e1;
            text-align: left;
            padding: 7px 11px;
            cursor: pointer;
            display: flex;
            align-items: center;
            gap: 10px;
            transition: background 0.14s ease, color 0.14s ease;
            width: 100%;
        }
        .hiwave-context-menu-item:hover {
            background: rgba(56, 189, 248, 0.14);
            color: #f8fafc;
        }
        .hiwave-context-menu-item:active {
            transform: scale(0.98);
        }
        .hiwave-context-menu-item.disabled {
            color: #64748b;
            cursor: default;
            opacity: 0.45;
        }
        .hiwave-context-menu-item.disabled:hover {
            background: transparent;
        }
        .hiwave-context-menu-item .icon {
            width: 18px;
            text-align: center;
            font-size: 13px;
            color: #38bdf8;
        }
        .hiwave-context-menu-divider {
            height: 1px;
            background: rgba(148, 163, 184, 0.14);
            margin: 4px 8px;
        }
    `;
    document.head.appendChild(style);

    // Create menu element
    const menu = document.createElement('div');
    menu.className = 'hiwave-context-menu';
    document.body.appendChild(menu);

    let menuVisible = false;
    let currentContext = null;

    // Helper to get unique selector path for element (for Inspect Element)
    function getElementPath(element) {
        if (!element || element === document.body) return 'body';
        if (element === document.documentElement) return 'html';
        if (element.nodeType !== Node.ELEMENT_NODE) return '';

        const parts = [];
        let current = element;

        while (current && current !== document.body && current.nodeType === Node.ELEMENT_NODE) {
            let selector = current.tagName.toLowerCase();

            if (current.id) {
                selector += '#' + CSS.escape(current.id);
                parts.unshift(selector);
                break;
            } else {
                const classes = Array.from(current.classList).slice(0, 2);
                if (classes.length > 0) {
                    selector += '.' + classes.map(c => CSS.escape(c)).join('.');
                }

                const parent = current.parentElement;
                if (parent) {
                    const siblings = Array.from(parent.children).filter(
                        el => el.tagName === current.tagName
                    );
                    if (siblings.length > 1) {
                        const index = siblings.indexOf(current) + 1;
                        selector += ':nth-child(' + index + ')';
                    }
                }
            }

            parts.unshift(selector);
            current = current.parentElement;
        }

        return 'body > ' + parts.join(' > ');
    }

    const handler = {
        detectContext(event) {
            const target = event.target;
            const selection = window.getSelection();
            const selectedText = selection ? selection.toString().trim() : '';

            let linkElement = target.closest('a[href]');
            let linkUrl = linkElement ? linkElement.href : null;

            let imageUrl = null;
            if (target.tagName === 'IMG' && target.src) {
                imageUrl = target.src;
            }

            return {
                x: event.clientX,
                y: event.clientY,
                linkUrl: linkUrl,
                imageUrl: imageUrl,
                selectedText: selectedText,
                pageUrl: location.href,
                pageTitle: document.title,
                elementPath: getElementPath(target)
            };
        },

        buildMenuItems(context) {
            const items = [];

            // Navigation items
            items.push(
                { label: 'Back', icon: '\u2190', action: 'go_back' },
                { label: 'Forward', icon: '\u2192', action: 'go_forward' },
                { label: 'Reload', icon: '\u21BB', action: 'reload' },
                { type: 'divider' }
            );

            // Selection items
            if (context.selectedText) {
                const truncated = context.selectedText.length > 25
                    ? context.selectedText.substring(0, 25) + '...'
                    : context.selectedText;
                items.push(
                    { label: 'Copy', icon: '\uD83D\uDCCB', action: 'copy_selection' },
                    { label: 'Search "' + truncated + '"', icon: '\uD83D\uDD0D', action: 'search_selection' },
                    { type: 'divider' }
                );
            }

            // Link items
            if (context.linkUrl) {
                items.push(
                    { label: 'Open Link in New Tab', icon: '\u2197', action: 'open_link_new_tab' },
                    { label: 'Copy Link', icon: '\uD83D\uDD17', action: 'copy_link' },
                    { type: 'divider' }
                );
            }

            // Image items
            if (context.imageUrl) {
                items.push(
                    { label: 'Open Image in New Tab', icon: '\uD83D\uDDBC', action: 'open_image_new_tab' },
                    { label: 'Copy Image URL', icon: '\uD83D\uDD17', action: 'copy_image_url' },
                    { type: 'divider' }
                );
            }

            // Always show these
            items.push(
                { label: 'Copy Page URL', icon: '\uD83D\uDD17', action: 'copy_page_url' },
                { label: 'Add to Shelf', icon: '\uD83D\uDCE5', action: 'shelf_active' },
                { type: 'divider' },
                { label: 'Inspect Element', icon: '\uD83D\uDD0D', action: 'inspect_element' }
            );

            return items;
        },

        renderMenu(items, x, y) {
            const element = (tag, className, text) => {
                const made = document.createElement(tag);
                if (className) made.className = className;
                if (text) made.textContent = text;
                return made;
            };
            menu.textContent = '';
            for (const item of items) {
                if (item.type === 'divider') {
                    menu.appendChild(element('div', 'hiwave-context-menu-divider'));
                    continue;
                }
                const btn = element('button', 'hiwave-context-menu-item' + (item.disabled ? ' disabled' : ''));
                btn.dataset.action = item.action;
                if (item.icon) btn.appendChild(element('span', 'icon', item.icon));
                btn.appendChild(element('span', '', item.label));
                btn.onclick = (e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (item.disabled) return;
                    this.handleAction(item.action);
                };
                menu.appendChild(btn);
            }

            // Position menu
            const menuWidth = 200;
            const menuHeight = menu.offsetHeight || 300;
            const left = Math.max(8, Math.min(x, window.innerWidth - menuWidth - 8));
            const top = Math.max(8, Math.min(y, window.innerHeight - menuHeight - 8));
            menu.style.left = left + 'px';
            menu.style.top = top + 'px';

            // Show menu
            menu.classList.add('visible');
            menuVisible = true;
        },

        hideMenu() {
            menu.classList.remove('visible');
            menuVisible = false;
            currentContext = null;
        },

        handleAction(action) {
            // Save context before hiding (hideMenu clears it)
            const ctx = currentContext;
            this.hideMenu();

            switch (action) {
                case 'go_back':
                    this.sendIpc('go_back');
                    break;
                case 'go_forward':
                    this.sendIpc('go_forward');
                    break;
                case 'reload':
                    location.reload();
                    break;
                case 'copy_selection':
                    if (ctx && ctx.selectedText) {
                        this.copyToClipboard(ctx.selectedText);
                    }
                    break;
                case 'search_selection':
                    if (ctx && ctx.selectedText) {
                        this.sendIpc('create_tab', { url: 'https://duckduckgo.com/?q=' + encodeURIComponent(ctx.selectedText) });
                    }
                    break;
                case 'open_link_new_tab':
                    if (ctx && ctx.linkUrl) {
                        this.sendIpc('create_tab', { url: ctx.linkUrl });
                    }
                    break;
                case 'copy_link':
                    if (ctx && ctx.linkUrl) {
                        this.copyToClipboard(ctx.linkUrl);
                    }
                    break;
                case 'open_image_new_tab':
                    if (ctx && ctx.imageUrl) {
                        this.sendIpc('create_tab', { url: ctx.imageUrl });
                    }
                    break;
                case 'copy_image_url':
                    if (ctx && ctx.imageUrl) {
                        this.copyToClipboard(ctx.imageUrl);
                    }
                    break;
                case 'copy_page_url':
                    this.copyToClipboard(location.href);
                    break;
                case 'shelf_active':
                    this.sendIpc('add_to_shelf', { tab_id: 'active' });
                    break;
                case 'inspect_element':
                    if (ctx && ctx.elementPath) {
                        this.sendIpc('inspect_element', { path: ctx.elementPath });
                    }
                    break;
            }
        },

        copyToClipboard(text) {
            navigator.clipboard.writeText(text).catch(() => {
                // Fallback for older browsers
                const textarea = document.createElement('textarea');
                textarea.value = text;
                textarea.style.position = 'fixed';
                textarea.style.opacity = '0';
                document.body.appendChild(textarea);
                textarea.select();
                document.execCommand('copy');
                document.body.removeChild(textarea);
            });
        },

        sendIpc(cmd, data) {
            if (window.ipc && window.ipc.postMessage) {
                const msg = data ? { cmd: cmd, ...data } : { cmd: cmd };
                window.ipc.postMessage(JSON.stringify(msg));
            }
        },

        handleContextMenu(event) {
            const target = event.target;
            const tagName = target.tagName;

            // Allow native context menu for form elements
            if (tagName === 'INPUT' || tagName === 'TEXTAREA' || target.isContentEditable) {
                return;
            }

            // Don't intercept if inside our own menu
            if (target.closest('.hiwave-context-menu')) {
                return;
            }

            event.preventDefault();
            event.stopPropagation();

            currentContext = this.detectContext(event);
            const items = this.buildMenuItems(currentContext);
            this.renderMenu(items, event.clientX, event.clientY);
        },

        init() {
            document.addEventListener('contextmenu', (e) => this.handleContextMenu(e), true);

            // Hide menu on click outside or Escape
            document.addEventListener('click', (e) => {
                if (menuVisible && !e.target.closest('.hiwave-context-menu')) {
                    this.hideMenu();
                }
            }, true);

            document.addEventListener('keydown', (e) => {
                if (e.key === 'Escape' && menuVisible) {
                    this.hideMenu();
                }
            }, true);

            // Hide on scroll
            window.addEventListener('scroll', () => {
                if (menuVisible) {
                    this.hideMenu();
                }
            }, true);
        }
    };

    handler.init();
    window.__hiwaveContextMenu = handler;
})();
