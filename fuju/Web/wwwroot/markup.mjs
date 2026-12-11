// Load the local renderer only when Markdown needs it. Work is serialized so a thread with many
// formulae retains one copy of the font and grammar data.
let worker;
let pending = Promise.resolve();
const encoder = new TextEncoder();

export function renderMarkup(request) {
    if (request.length > 4 * 1024 * 1024) return Promise.reject(new Error('Markup request is too large.'));
    const job = pending.then(() => new Promise((resolve, reject) => {
        const input = encoder.encode(request);
        if (input.length > 4 * 1024 * 1024) { reject(new Error('Markup request is too large.')); return; }
        worker ??= new Worker(new URL('./markup-worker.mjs', import.meta.url), { type: 'module' });
        function fail(why) {
            clearTimeout(timer);
            worker.terminate();
            worker = null;
            reject(new Error(why));
        }
        const timer = setTimeout(() => fail('Markup rendering timed out.'), 15000);
        worker.onmessage = event => {
            clearTimeout(timer);
            if (event.data.error) fail(event.data.error);
            else resolve(event.data.result);
        };
        worker.onerror = event => fail(event.message || 'Could not load the markup renderer.');
        worker.postMessage(input, [input.buffer]);
    }));
    pending = job.catch(() => {});
    return job;
}
