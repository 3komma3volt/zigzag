// ZigZag's machine-file engine for JavaScript: read, check, fix and
// convert embroidery machine files. Runs in browsers, Web Workers,
// Node 18+, Deno and Cloudflare Workers; nothing is uploaded anywhere.
//
//   import { load } from "./index.js";
//   const zz = await load();
//   const design = zz.read(bytes, "pes");
//   design.info();               // name, numbers, threads
//   design.check();              // what's wrong, what was fixed, ready to sew?
//   design.write("dst");         // Uint8Array, converted as it was
//   design.write("dst", { fixed: true });
//   design.stitches();           // [{ color, runs: [{ trimBefore, points }] }]
//   design.free();

const td = new TextDecoder();
const te = new TextEncoder();

/** Load the engine. `source`: the .wasm as a URL, Response, bytes or an
 * already compiled WebAssembly.Module (as Cloudflare Workers and some
 * bundlers give it). By default, zigzag.wasm beside this file. */
export async function load(source = new URL("./zigzag.wasm", import.meta.url)) {
  let module;
  if (source instanceof WebAssembly.Module) {
    module = source;
  } else if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) {
    module = await WebAssembly.compile(source);
  } else {
    if (typeof source === "string") source = new URL(source, import.meta.url);
    if (source instanceof URL && source.protocol === "file:") {
      const { readFile } = await import("node:fs/promises");
      module = await WebAssembly.compile(await readFile(source));
    } else {
      const res = source instanceof Response ? source : await fetch(source);
      if (!res.ok) throw new Error(`couldn't load ZigZag's engine: ${res.status} ${res.url}`);
      module = WebAssembly.compileStreaming && res.headers.get("content-type") === "application/wasm"
        ? await WebAssembly.compileStreaming(res)
        : await WebAssembly.compile(await res.arrayBuffer());
    }
  }
  const { exports } = await WebAssembly.instantiate(module, {});
  return new Engine(exports);
}

export class Engine {
  /** Machine formats it reads and writes (lower case, no dot). */
  reads;
  writes;
  #x;
  #broken = null;
  #designs = new FinalizationRegistry((h) => this.#call(() => this.#x.zz_drop(h), true));

  constructor(exports) {
    this.#x = exports;
    this.#ok(exports.zz_formats());
    ({ reads: this.reads, writes: this.writes } = JSON.parse(td.decode(this.#out())));
  }

  /** The engine's version (ZigZag's). */
  get version() {
    this.#ok(this.#x.zz_version());
    return td.decode(this.#out());
  }

  /** Read a machine file. `ext`: its format ("pes", ".dst", a file name
   * works too). Throws if it can't be read. */
  read(bytes, ext) {
    if (bytes instanceof ArrayBuffer) bytes = new Uint8Array(bytes);
    ext = String(ext).split(".").pop();
    const h = this.#call(() => {
      const [p, n] = this.#put(bytes);
      const [e, en] = this.#put(te.encode(ext));
      return this.#x.zz_read(p, n, e, en);
    });
    if (h === 0) throw new Error(td.decode(this.#out()));
    const d = new Design(this, h);
    this.#designs.register(d, h, d);
    return d;
  }

  // (For Design.)
  _json(h, f) {
    this.#call(() => this.#ok(f(this.#x, h)));
    return JSON.parse(td.decode(this.#out()));
  }
  _bytes(h, f) {
    this.#call(() => this.#ok(f(this.#x, h)));
    return this.#out().slice();
  }
  _str(s) {
    return this.#put(te.encode(s));
  }
  _drop(d, h) {
    this.#designs.unregister(d);
    this.#call(() => this.#x.zz_drop(h), true);
  }

  #call(f, quiet = false) {
    if (this.#broken) {
      if (quiet) return;
      throw new Error(`ZigZag's engine stopped earlier (${this.#broken}); load() a new one`);
    }
    try {
      return f();
    } catch (e) {
      if (e instanceof WebAssembly.RuntimeError) {
        this.#broken = e.message;
        if (quiet) return;
        throw new Error(`ZigZag's engine stopped (${e.message}); load() a new one`);
      }
      throw e;
    }
  }
  #ok(code) {
    if (code !== 0) throw new Error(td.decode(this.#out()));
  }
  #put(bytes) {
    const p = this.#x.zz_alloc(bytes.length);
    new Uint8Array(this.#x.memory.buffer, p, bytes.length).set(bytes);
    return [p, bytes.length];
  }
  #out() {
    return new Uint8Array(this.#x.memory.buffer, this.#x.zz_out_ptr(), this.#x.zz_out_len());
  }
}

export class Design {
  #zz;
  #h;
  constructor(zz, h) {
    this.#zz = zz;
    this.#h = h;
  }

  #handle() {
    if (!this.#h) throw new Error("this design was freed");
    return this.#h;
  }

  /** Name, format, notes on the file, numbers and threads (as read). */
  info() {
    return this.#zz._json(this.#handle(), (x, h) => x.zz_info(h));
  }

  /** What's wrong with the file, the safe fixes made, and whether the
   * fixed design is ready to sew. */
  check() {
    return this.#zz._json(this.#handle(), (x, h) => x.zz_check(h));
  }

  /** A machine file of it: as it was read, or `{ fixed: true }`. */
  write(ext, { fixed = false } = {}) {
    const h = this.#handle();
    return this.#zz._bytes(h, (x, h) => {
      const [e, en] = this.#zz._str(String(ext).split(".").pop());
      return x.zz_write(h, e, en, fixed ? 1 : 0);
    });
  }

  /** Its stitches, in millimetres (x right, y down), in sewing order:
   * [{ color: "#rrggbb", runs: [{ trimBefore, points: Float32Array [x, y, x, y…] }] }].
   * A run's points are sewn one after another; between runs the machine
   * jumps, or cuts the thread first where `trimBefore`. */
  stitches({ fixed = false } = {}) {
    const b = this.#zz._bytes(this.#handle(), (x, h) => x.zz_stitches(h, fixed ? 1 : 0));
    const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
    let at = 0;
    const u32 = () => ((at += 4), v.getUint32(at - 4, true));
    const blocks = [];
    const counts = [];
    for (let i = u32(); i > 0; i--) {
      const color = "#" + [0, 1, 2].map((k) => b[at + k].toString(16).padStart(2, "0")).join("");
      at += 4;
      const runs = [];
      for (let r = u32(); r > 0; r--) {
        const trimBefore = u32() === 1;
        counts.push(u32());
        runs.push({ trimBefore, points: null });
      }
      blocks.push({ color, runs });
    }
    // The points follow, every run's in order (copied out of the module's memory).
    const all = new Float32Array(b.buffer.slice(b.byteOffset + at, b.byteOffset + b.byteLength));
    let p = 0;
    let c = 0;
    for (const block of blocks)
      for (const run of block.runs) {
        run.points = all.subarray(p, (p += counts[c++] * 2));
      }
    return blocks;
  }

  /** Let go of it in the engine (it's also let go when garbage collected). */
  free() {
    if (this.#h) this.#zz._drop(this, this.#h);
    this.#h = 0;
  }
}

// `using design = zz.read(…)` frees it at the end of the block, where
// the runtime has explicit resource management.
if (typeof Symbol.dispose === "symbol") {
  Design.prototype[Symbol.dispose] = function () {
    this.free();
  };
}
