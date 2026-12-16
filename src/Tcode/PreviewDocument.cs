using System.Text.Json.Nodes;

namespace Tcode;

// The native views expose the live DOM only through their own script engine.
// Bind DOM reads and input events there. Keep the protocol, deadlines, targeting
// policy and accessibility projection in managed code.
internal sealed class PreviewDocument(Func<string, bool, Task<JsonNode?>> execute)
{
    // A view can change documents without changing its URL. Use a different
    // element namespace for every document, including reloads of the same URL.
    internal const string Initialize = """
        if (!globalThis.__tcodeView) {
            const d = { generation:0, snapshot:0, pending:false, refs:new Map(), ids:new WeakMap(),
                next:Math.floor(Math.random()*1e12), stats:{entries:0, errors:0, warnings:0, recentErrors:[]} };
            Object.defineProperty(globalThis, "__tcodeView", {value:d});
            d.observe = w => {
                if (d.ids.has(w.document)) return;
                d.ids.set(w.document, true);
                for (const name of ["pointerdown","keydown","touchstart","paste","drop"])
                    w.addEventListener(name, e => {if(e.isTrusted){ d.generation++; d.pending=true; }}, {capture:true,passive:true});
            };
            d.observe(window);
            d.ref = el => {
                if (!d.ids.has(el)) {
                    const id = "e"+(++d.next);
                    d.ids.set(el,id);
                    d.refs.set(id,new WeakRef(el));
                }
                return d.ids.get(el);
            };
            window.addEventListener("error", e => {
                if (!e.message) return;
                const s = d.stats;
                s.entries++; s.errors++;
                s.recentErrors.unshift({source:"engine",text:e.message.slice(0,2000),location:e.filename});
                s.recentErrors.length=Math.min(10,s.recentErrors.length);
            },true);
        }
        """;

    internal const string ConsoleObserver = """
        if (!globalThis.__tcodeLogs) {
            const logs={entries:0,errors:0,warnings:0,recentErrors:[]};
            Object.defineProperty(globalThis,"__tcodeLogs",{value:logs});
            for (const level of ["error","warn","info","debug","log"]) {
                const original=console[level];
                console[level]=function(...args) {
                    original.apply(this,args);
                    logs.entries++;
                    if (level==="warn") logs.warnings++;
                    if (level==="error") {
                        logs.errors++;
                        let text="";
                        try { text=args.map(String).join(" ").slice(0,2000); } catch {}
                        logs.recentErrors.unshift({source:"script",text});
                        logs.recentErrors.length=Math.min(logs.recentErrors.length,10);
                    }
                };
            }
            addEventListener("unhandledrejection",e=>console.error(e.reason));
        }
        """;

    private const string ReadNode = """
        const read = (el, depth=0) => {
            const w=el.ownerDocument.defaultView, a=k=>el.getAttribute(k), yes=k=>a("aria-"+k)==="true";
            const trim=t=>String(t||"").replace(/\s+/g," ").trim().slice(0,2048);
            const text=n=>trim(n?.innerText||n?.textContent);
            const tag=el.localName, input=tag==="input", type=input?el.type:"";
            const content=el.isContentEditable&&!el.parentElement?.isContentEditable;
            const names=(a("aria-labelledby")||"").split(/\s+/).map(id=>text(el.getRootNode().getElementById?.(id))).join(" ");
            const value=type==="password"?"•".repeat(Math.min(12,el.value.length)):
                type==="file"?"":tag==="select"?Array.from(el.selectedOptions,o=>o.label).join(", "):
                input||tag==="textarea"?el.value:content?text(el):a("aria-valuetext")||a("aria-valuenow")||a("value");
            const clickable=el.hasAttribute("onclick") || el.tabIndex>=0 ||
                (w.getComputedStyle(el).cursor==="pointer" && el.parentElement && w.getComputedStyle(el.parentElement).cursor!=="pointer");
            return {ref:d.ref(el),tag,type,depth,role:trim(a("role")),scope:a("scope"),alt:a("alt"),
                label:trim(names)||trim(a("aria-label"))||trim(Array.from(el.labels||[],text).join(" "))||
                      (tag==="fieldset"?text(el.querySelector("legend")):text(el.caption)),
                title:trim(a("title")),placeholder:trim(a("placeholder")),href:a("href")?.slice(0,4096),
                level:trim(a("aria-level")),many:!!el.multiple||el.size>1,list:el.hasAttribute("list"),
                editable:!!content,nested:!!el.parentElement?.closest("article,aside,main,nav,section"),
                clickable:!!clickable,content:text(el),value:String(value||"").slice(0,4096),
                text:trim(Array.from(el.childNodes,n=>n.nodeType===3?n.nodeValue:"").join(" ")),
                selected:!!el.selected||yes("selected"),disabled:!!el.disabled||yes("disabled"),
                checked:a("aria-checked")??(input&&/^(checkbox|radio)$/.test(type)?(el.indeterminate?"mixed":String(el.checked)):null),
                expanded:el.hasAttribute("aria-expanded")?yes("expanded"):tag==="details"?el.open:null,
                required:!!el.required||yes("required"),readonly:!!el.readOnly||yes("readonly"),
                focused:el===el.getRootNode().activeElement && tag!=="body"};
        };
        """;

    private const string Snapshot = """
        const nodes=[];
        let trimmed=false;
        for (const [id,ref] of d.refs) if(!ref.deref()?.isConnected)d.refs.delete(id);
        function visit(el, depth) {
            if (!el||!el.localName||/^(head|script|style|template|meta|base|link|title|noscript)$/.test(el.localName)) return;
            if (depth>128||nodes.length>=8000) {trimmed=true;return;}
            const style=el.ownerDocument.defaultView.getComputedStyle(el);
            if (el.hidden||el.getAttribute("aria-hidden")==="true"||style.display==="none"||style.visibility==="hidden") return;
            nodes.push(read(el,depth));
            if (el.localName==="iframe") {
                try { if(el.contentDocument) {d.observe(el.contentWindow);visit(el.contentDocument.body,depth+1);} } catch {}
                return;
            }
            const children=el.localName==="slot"?el.assignedElements({flatten:true}):null;
            for(const child of children?.length?children:(el.shadowRoot||el).children)visit(child,depth+1);
        }
        visit(document.body,0);
        d.snapshot=d.generation;
        d.pending=false;
        return {url:location.href,title:document.title,loading:document.readyState!=="complete",generation:d.generation,nodes,trimmed};
        """;

    private const string Geometry = """
        let box=el.getBoundingClientRect();
        if(box.left<0||box.top<0||box.bottom>w.innerHeight||box.right>w.innerWidth||w!==window) {
            el.scrollIntoView({block:"center",inline:"center",behavior:"instant"});
            box=el.getBoundingClientRect();
        }
        let x=box.left,y=box.top,parent=w;
        while (parent!==window && parent.frameElement) {
            const f=parent.frameElement,r=f.getBoundingClientRect();
            x+=r.left+f.clientLeft; y+=r.top+f.clientTop; parent=parent.parent;
        }
        return {x,y,width:box.width,height:box.height,scrollX,scrollY,dpr:devicePixelRatio,
            viewportWidth:innerWidth,viewportHeight:innerHeight,target};
        """;

    private const string Click = """
        el.scrollIntoView({block:"center",inline:"center",behavior:"instant"});
        const b=el.getBoundingClientRect(), init={clientX:b.left+b.width/2,clientY:b.top+b.height/2,
            view:w,bubbles:true,cancelable:true,composed:true};
        const pointer=(t)=>el.dispatchEvent(new (t.startsWith("pointer")?w.PointerEvent:w.MouseEvent)(t,init));
        pointer("pointerdown");
        if(pointer("mousedown"))el.focus?.({preventScroll:true});
        pointer("pointerup"); pointer("mouseup");
        if (typeof el.click==="function") el.click(); else pointer("click");
        return {ok:true,target};
        """;

    private const string Input = """
        const edit=(text,replace)=>{
            if(el.disabled||el.readOnly)throw Error("element is not editable");
            if(el.localName==="input"||el.localName==="textarea"){
                if(el.type==="file")throw Error("file inputs require the file picker");
                const proto=el.localName==="input"?w.HTMLInputElement.prototype:w.HTMLTextAreaElement.prototype;
                const start=replace?0:el.selectionStart??el.value.length, end=replace?el.value.length:el.selectionEnd??start;
                Object.getOwnPropertyDescriptor(proto,"value").set.call(el,el.value.slice(0,start)+text+el.value.slice(end));
                try{el.setSelectionRange(start+text.length,start+text.length);}catch{}
            } else if(el.isContentEditable) {
                if(replace)el.textContent=text;
                else {
                    const s=w.getSelection(), r=s?.rangeCount?s.getRangeAt(0):w.document.createRange();
                    if(!el.contains(r.commonAncestorContainer)){r.selectNodeContents(el);r.collapse(false);}
                    r.deleteContents();
                    const node=w.document.createTextNode(text);
                    r.insertNode(node);r.setStartAfter(node);r.collapse(true);
                    s?.removeAllRanges();s?.addRange(r);
                }
            } else throw Error("element is not editable");
            el.dispatchEvent(new w.InputEvent("input",{bubbles:true,composed:true,inputType:"insertText",data:text}));
            if(replace)el.dispatchEvent(new w.Event("change",{bubbles:true}));
        };
        """;

    private const string Press = """
        const init={...args.keys,bubbles:true,cancelable:true,composed:true};
        if(el.dispatchEvent(new w.KeyboardEvent("keydown",init))) {
            if(args.insert && (el.localName==="input"||el.localName==="textarea"||el.isContentEditable)) edit(init.key,false);
            if(init.key==="Enter"&&el.localName==="input")el.form?.requestSubmit();
            if(init.key==="Enter"&&el.localName==="button")el.click();
        }
        el.dispatchEvent(new w.KeyboardEvent("keyup",init));
        return {ok:true,key:init.key,target};
        """;

    private const string Focused = """
        let el=document.activeElement||document.body;
        for(;;){
            const inner=el?.shadowRoot?.activeElement||el?.contentDocument?.activeElement;
            if(!inner||inner===el)break;
            el=inner;
        }
        """;

    private static string Target(JsonObject args)
    {
        if (args["ref"] != null)
            return """
                const el=d.refs.get(args.ref.replace(/^@/,""))?.deref();
                if(!el?.isConnected||el.ownerDocument.defaultView?.document!==el.ownerDocument)
                    throw Error("This reference is stale; take a new snapshot");
                if(d.snapshot!==d.generation)throw Error("The user acted on this page; take a new snapshot");
                """;
        if (args["selector"] != null)
            return """
                const el=document.querySelector(args.selector);
                if(!el)throw Error("No element matches this selector");
                """;
        throw new InvalidOperationException("Provide a reference or a CSS selector.");
    }

    private Task<JsonNode?> Run(string code, CancellationToken token) =>
        execute(Initialize + "\nconst d=globalThis.__tcodeView;\n" + code, true).WaitAsync(token);

    internal async Task<bool> TakeInput(CancellationToken token) =>
        (bool?)await Run("const pending=d.pending;d.pending=false;return pending;", token) == true;

    internal async Task<JsonObject> Invoke(string method, JsonObject args, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (method == "status") return await Status(token);
        if (method == "snapshot")
            return PreviewOutline.Format((JsonObject)(await Run(ReadNode + Snapshot, token)
                ?? throw new InvalidOperationException("No document to snapshot.")));
        if (method == "press")
        {
            var key = (string?)args["key"] ?? "";
            bool Has(string name) => args["modifiers"] is JsonArray modifiers && modifiers.Any(m => (string?)m == name);
            args["keys"] = new JsonObject
            {
                ["key"] = key, ["altKey"] = Has("Alt"), ["ctrlKey"] = Has("Control"),
                ["metaKey"] = Has("Meta"), ["shiftKey"] = Has("Shift")
            };
            args["insert"] = key.EnumerateRunes().Count() == 1 && !Has("Control") && !Has("Meta") && !Has("Alt");
        }
        var prefix = "const args=" + args.ToJsonString() + ";\n";
        const string scroll = "scrollBy({left:args.delta_x,top:args.delta_y,behavior:'instant'});";
        if (method == "scroll" && args["ref"] == null && args["selector"] == null)
            return (JsonObject)(await Run(prefix + scroll + "return {x:scrollX,y:scrollY};", token))!;
        var source = prefix + ReadNode + (method == "press" ? Focused : Target(args)) +
            "\nconst w=el.ownerDocument.defaultView,target=read(el);\n";
        source += method switch
        {
            "rect" => Geometry,
            "click" => Click,
            "type" => Input + "el.focus();edit(args.text,true);return {ok:true,target};",
            "press" => Input + Press,
            "scroll" => "el." + scroll + "return {scrollLeft:el.scrollLeft,scrollTop:el.scrollTop,target};",
            _ => throw new InvalidOperationException("Unknown document action.")
        };
        var result = await Run(source, token) as JsonObject ?? throw new InvalidOperationException("The document was closed.");
        if (result["target"] is { } element) result["target"] = PreviewOutline.Describe(element);
        return result;
    }

    private async Task<JsonObject> Status(CancellationToken token)
    {
        var result = (JsonObject)(await Run("""
            return {url:location.href,title:document.title,loading:document.readyState!=="complete",
                generation:d.generation,console:d.stats,width:innerWidth,height:innerHeight};
            """, token) ?? throw new InvalidOperationException("No preview document."));
        var stats = (JsonObject)result["console"]!;
        // Console calls live in the document's world. Normal tool commands and
        // their element handles always run in the isolated world where available.
        var logs = await execute(ConsoleObserver + "\nreturn {url:location.href,logs:globalThis.__tcodeLogs};", false).WaitAsync(token);
        if ((string?)logs?["url"] == (string?)result["url"] && logs?["logs"] is JsonObject data)
        {
            foreach (var key in new[] { "entries", "errors", "warnings" })
                if (data[key] is JsonValue count && count.TryGetValue<int>(out var n) && n > 0)
                    stats[key] = (long?)stats[key] + n;
            var recent = (JsonArray)stats["recentErrors"]!;
            if (data["recentErrors"] is JsonArray messages)
                foreach (var message in messages.OfType<JsonObject>().Take(10 - recent.Count))
                    if (message["text"] is JsonValue text && text.TryGetValue<string>(out var value))
                        recent.Add((JsonNode)new JsonObject { ["source"] = "script", ["text"] = value[..Math.Min(2000, value.Length)] });
        }
        return result;
    }

    internal async Task<JsonObject> WaitFor(JsonObject conditions, Func<string, bool> committed,
        Func<string?> failure, CancellationToken token)
    {
        var timeout = (long?)conditions["timeout_ms"] ?? 15_000;
        var deadline = Environment.TickCount64 + timeout;
        var selector = (string?)conditions["selector"];
        var text = (string?)conditions["text"];
        var url = (string?)conditions["url_includes"];
        var body = "const c=" + conditions.ToJsonString() + ";\n" + """
            let found=false;
            try {found=c.selector==null||!!document.querySelector(c.selector);} catch {}
            return {url:location.href,selector:found,text:c.text==null||
                (document.body?.innerText||document.body?.textContent||"").includes(c.text)};
            """;
        List<string> pending = [];
        do
        {
            token.ThrowIfCancellationRequested();
            if (failure() is { } error) throw new InvalidOperationException(error);
            JsonObject? page = null;
            try
            {
                var remaining = TimeSpan.FromMilliseconds(Math.Max(1, deadline - Environment.TickCount64));
                page = await Run(body, token).WaitAsync(remaining, token) as JsonObject;
            }
            catch (Exception ex) when (ex is InvalidOperationException or IOException or TimeoutException)
            {
                // An in-flight invocation can lose its execution context in a redirect.
                if (failure() is { } reason) throw new InvalidOperationException(reason, ex);
            }
            if (page == null && pending.Count > 0 && Environment.TickCount64 >= deadline) break;
            pending.Clear();
            string current = (string?)page?["url"] ?? "";
            if (!committed(current) || page == null) pending.Add("navigation");
            if (selector != null && (bool?)page?["selector"] != true) pending.Add("selector");
            if (text != null && (bool?)page?["text"] != true) pending.Add("text");
            if (url != null && !current.Contains(url, StringComparison.Ordinal)) pending.Add("urlIncludes");
            if (pending.Count == 0)
                return new() { ["matched"] = true, ["url"] = current, ["pending"] = new JsonArray() };
            long left = deadline - Environment.TickCount64;
            if (left <= 0) break;
            await Task.Delay((int)Math.Min(left, 50), token);
        } while (true);
        throw new TimeoutException("Preview wait timed out waiting for " + string.Join(", ", pending) + ".");
    }
}
