let module;
const decoder = new TextDecoder();

self.onmessage = async ({ data }) => {
    try {
        module ??= (async () => {
            const response = await fetch(new URL('./tcode-markup.wasm', import.meta.url));
            if (!response.ok) throw new Error('Could not load the markup renderer.');
            return (await WebAssembly.instantiate(await response.arrayBuffer())).instance.exports;
        })();
        const api = await module;
        const input = api.markup_input(data.length);
        if (!input) throw new Error('Markup request is too large.');
        new Uint8Array(api.memory.buffer, input, data.length).set(data);
        const length = api.markup_render();
        const result = decoder.decode(new Uint8Array(api.memory.buffer, api.markup_output(), length));
        self.postMessage({ result });
    } catch (error) {
        module = null;
        self.postMessage({ error: String(error.message || error) });
    }
};
