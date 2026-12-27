if (typeof makeProxy === "undefined") globalThis.makeProxy = (target, handler) => new Proxy(target, handler);
print(makeProxy(Intl, {}).RelativeTimeFormat === Intl.RelativeTimeFormat);
