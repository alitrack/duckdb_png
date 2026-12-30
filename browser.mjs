const base = "target/web/";
const routes = new Map(
  ["index.js", "duckdb-browser-eh.worker.js", "duckdb-eh.wasm"].map((n) => [
    "/" + n,
    base + n,
  ]),
);
routes.set(
  "/v1.5.6/wasm_eh/png.duckdb_extension.wasm",
  "target/png.duckdb_extension.wasm",
);
routes.set(
  "/v1.5.6/wasm_eh/parquet.duckdb_extension.wasm",
  base + "parquet.duckdb_extension.wasm",
);
routes.set("/still.parquet", "../faa-wasm/still.parquet");
import { chromium } from "./target/web/node_modules/playwright/index.mjs";
import { createRequire } from "node:module";
const chrome = createRequire(
  new URL("./target/web/package.json", import.meta.url),
)("@sparticuz/chromium").default;
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
const server = http.createServer((req, res) => {
  const name = new URL(req.url, "http://localhost").pathname;
  if (name === "/index.html") {
    res.setHeader("Content-Type", "text/html");
    res.end("<title>Test</title>");
    return;
  }
  const file = routes.get(name);
  if (!file || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
    res.writeHead(404);
    res.end();
    return;
  }
  res.setHeader(
    "Content-Type",
    {
      ".js": "text/javascript",
      ".mjs": "text/javascript",
      ".html": "text/html",
      ".wasm": "application/wasm",
    }[path.extname(file)] || "application/octet-stream",
  );
  fs.createReadStream(file).pipe(res);
});
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const browser = await chromium.launch({
  executablePath: await chrome.executablePath(),
  args: ["--disable-gpu", "--no-sandbox"],
});
console.log(browser.version());
try {
  const page = await browser.newPage();
  page.on("console", (m) => console.log(m.text().slice(0, 700)));
  page.on("pageerror", (e) => console.error(e));
  page.on("requestfailed", (r) => console.log(r.url()));
  await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
  const sql = fs
    .readFileSync("examples/faa.sql", "utf8")
    .replaceAll("../faa-wasm/", "")
    .replaceAll("target/", "")
    .replaceAll("(FORMAT PNG,", "(FORMAT PNG, USE_TMP_FILE false,");
  for (let i = 0; i < 24; i++)
    routes.set(`/data/${i}.parquet`, `../faa-wasm/data/${i}.parquet`);
  await page.exposeFunction("saveChunk", (name, chunk) => {
    if (!["day.png", "still.png", "agg.png"].includes(name))
      throw Error("invalid name");
    fs.appendFileSync("target/browser-" + name, Buffer.from(chunk, "base64"));
  });
  for (const n of ["day.png", "still.png", "agg.png"])
    fs.writeFileSync("target/browser-" + n, "");
  await page.evaluate(async (sql) => {
    const d = await import("/index.js");
    const db = new d.AsyncDuckDB(
      new d.VoidLogger(),
      new Worker("/duckdb-browser-eh.worker.js"),
    );
    await db.instantiate(location.origin + "/duckdb-eh.wasm");
    await db.open({ allowUnsignedExtensions: true });
    const c = await db.connect();
    const version = String(await c.query("select version()"));
    console.log(version);
    if (!version.includes("v1.5.6")) throw Error("unexpected DuckDB build");
    await c.query(`SET custom_extension_repository='${location.origin}'`);
    await c.query("LOAD png");
    await c.query("LOAD parquet");
    for (const file of [
      "still.parquet",
      ...Array.from({ length: 24 }, (_, i) => `data/${i}.parquet`),
    ]) {
      const r = await fetch("/" + file);
      if (!r.ok) throw Error(file);
      await db.registerFileBuffer(file, new Uint8Array(await r.arrayBuffer()));
    }
    for (const name of ["still.png", "day.png"])
      await db.registerFileBuffer(name, new Uint8Array(0));
    async function save(name, b) {
      console.log(name, b.length);
      if (b[0] !== 137) throw Error("PNG signature");
      for (let i = 0; i < b.length; i += 49152)
        await window.saveChunk(
          name,
          btoa(String.fromCharCode(...b.subarray(i, i + 49152))),
        );
    }
    for (const q of sql.split(";").filter((q) => q.trim())) {
      console.log(q.trim().slice(0, 42));
      await c.query(q);
      if (q.includes("TO 'still.png'")) {
        await save("still.png", await db.copyFileToBuffer("still.png"));
        const pixels = q.slice(q.indexOf("(") + 1, q.lastIndexOf(") TO"));
        const result = await c.query(
          `SELECT png_agg(x,y,r,g,b,1024,1024) AS img FROM (${pixels}) p(x,y,r,g,b)`,
        );
        await save("agg.png", result.get(0).img);
      }
    }
    await save("day.png", await db.copyFileToBuffer("day.png"));
  }, sql);
} finally {
  await browser.close();
  server.close();
}
