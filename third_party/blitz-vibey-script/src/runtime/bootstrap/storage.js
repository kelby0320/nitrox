    // Nitrox: `localStorage` and `sessionStorage`, over the embedder's areas
    // through `__blitz_storage_op`, which this captures and no page can reach.
    // A document handed none, of no origin, throws a `SecurityError` at either.
    {
        const op = __blitz_storage_op;
        delete globalThis.__blitz_storage_op;
        const STORAGE = Object.freeze({});
        class Storage {
            #area;
            constructor(token, area) {
                if (token !== STORAGE) throw new TypeError("Illegal constructor");
                this.#area = area;
            }
            get length() { return op(this.#area, "length"); }
            key(n) { return op(this.#area, "key", Number(n)); }
            getItem(key) { return op(this.#area, "get", String(key)); }
            setItem(key, value) {
                if (!op(this.#area, "set", String(key), String(value))) {
                    throw new DOMException("The storage area is full.", "QuotaExceededError");
                }
            }
            removeItem(key) { op(this.#area, "remove", String(key)); }
            clear() { op(this.#area, "clear"); }
        }
        // An item reads and writes as a property too, as `localStorage.name`.
        const own = (t, p) => typeof p === "string" && !(p in Storage.prototype);
        const named = (storage) => new Proxy(storage, {
            get(t, p) {
                if (own(t, p)) {
                    const value = t.getItem(p);
                    return value === null ? undefined : value;
                }
                const value = Reflect.get(t, p, t);
                return typeof value === "function" ? value.bind(t) : value;
            },
            set(t, p, value) {
                if (!own(t, p)) return Reflect.set(t, p, value, t);
                t.setItem(p, value);
                return true;
            },
            has(t, p) { return own(t, p) ? t.getItem(p) !== null : p in t; },
            deleteProperty(t, p) {
                if (own(t, p)) t.removeItem(p);
                return true;
            },
            ownKeys(t) {
                const keys = [];
                for (let i = 0; i < t.length; i++) keys.push(t.key(i));
                return keys;
            },
            getOwnPropertyDescriptor(t, p) {
                if (!own(t, p)) return undefined;
                const value = t.getItem(p);
                if (value === null) return undefined;
                return { value, writable: true, enumerable: true, configurable: true };
            },
        });
        for (const [name, area] of [["localStorage", 0], ["sessionStorage", 1]]) {
            let storage = null;
            Object.defineProperty(globalThis, name, {
                configurable: true,
                enumerable: true,
                get() {
                    if (!op(area, "has")) {
                        throw new DOMException("Storage is denied to this document.", "SecurityError");
                    }
                    return storage || (storage = named(new Storage(STORAGE, area)));
                },
            });
        }
        globalThis.Storage = Storage;
    }
