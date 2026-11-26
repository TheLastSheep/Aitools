/* Shared first-party asset. Keep the copy under each custom-protocol mount. */
(() => {
  const root = document.documentElement;
  const toggle = document.querySelector('[data-language-toggle]');
  const storageKey = `aitools:language:${location.pathname}:${document.title}`;
  let language = 'zh-CN';
  try {
    if (localStorage.getItem(storageKey) === 'en') language = 'en';
  } catch {
    // Some guest storage contexts do not expose Web Storage.
  }
  const text = Array.from(document.querySelectorAll('[data-en]'), (element) => ({
    element, chinese: element.textContent, english: element.dataset.en,
  }));
  const attributes = ['placeholder', 'aria-label'].flatMap((name) =>
    Array.from(document.querySelectorAll(`[data-en-${name}]`), (element) => ({
      element, name, chinese: element.getAttribute(name), english: element.getAttribute(`data-en-${name}`),
    })),
  );
  const listeners = new Set();

  function apply() {
    root.lang = language;
    for (const { element, chinese, english } of text) {
      element.textContent = language === 'en' ? english : chinese;
    }
    for (const { element, name, chinese, english } of attributes) {
      element.setAttribute(name, language === 'en' ? english : chinese);
    }
    toggle.textContent = language === 'en' ? '简体中文' : 'English';
    toggle.lang = language === 'en' ? 'zh-CN' : 'en';
  }

  toggle.addEventListener('click', () => {
    language = language === 'en' ? 'zh-CN' : 'en';
    try {
      localStorage.setItem(storageKey, language);
    } catch {
      // Keep the live choice even when it cannot be saved.
    }
    apply();
    for (const listener of listeners) listener();
  });
  window.pluginLanguage = Object.freeze({
    text: (chinese, english) => language === 'en' ? english : chinese,
    onChange: (listener) => listeners.add(listener),
  });
  apply();
})();
