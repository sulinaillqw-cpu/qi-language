"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const vm = require("node:vm");
const childProcess = require("node:child_process");

const repoRoot = path.resolve(__dirname, "..", "..", "..");
const qiBin = process.env.QI_TEST_BIN || path.join(repoRoot, "target", "release", process.platform === "win32" ? "qi.exe" : "qi");

test("VS Code snippets JSON is valid and contains enterprise qi_std templates", () => {
    const snippets = JSON.parse(
        fs.readFileSync(path.join(__dirname, "..", "snippets", "qi.code-snippets"), "utf8")
    );
    for (const key of ["Decimal Money Calc", "Linear-Time Pattern Match", "Pure DateTime Change Window", "AI Tool Guardrail Rule"]) {
        assert.ok(snippets[key], `missing snippet: ${key}`);
        assert.ok(Array.isArray(snippets[key].body) && snippets[key].body.length > 0);
    }
});

test("VS Code commands qi.replayGolden and qi.verifyCartridge invoke real qi CLI", async () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "qi-vsc-cmd-"));
    const projDir = path.join(tmp, "crm_sample");
    const commands = new Map();
    const subscriptions = [];
    const logs = [];
    const notifications = [];

    try {
        // Scaffold a real CRM project and signed cartridge using qi CLI
        let res = childProcess.spawnSync(qiBin, ["new", "crm_sample", "--template", "crm"], { cwd: tmp, encoding: "utf8" });
        assert.equal(res.status, 0, res.stderr);
        res = childProcess.spawnSync(qiBin, ["cartridge", "keygen", "--private", "priv.hex", "--public", "pub.hex"], { cwd: projDir, encoding: "utf8" });
        assert.equal(res.status, 0, res.stderr);
        res = childProcess.spawnSync(qiBin, ["cartridge", "sign", "--tenant", "acme", "--version", "v1", "--sign-key", "priv.hex", "--out", "cartridge.envelope.json"], { cwd: projDir, encoding: "utf8" });
        assert.equal(res.status, 0, res.stderr);

        const disposable = { dispose() {} };
        const vscode = {
            window: {
                createOutputChannel: () => ({
                    append: (t) => logs.push(t),
                    appendLine: (t) => logs.push(t + "\n"),
                    show: () => {},
                    dispose: () => {},
                }),
                showInformationMessage: (m) => notifications.push(`info:${m}`),
                showErrorMessage: (m) => notifications.push(`err:${m}`),
            },
            workspace: {
                workspaceFolders: [{ uri: { fsPath: projDir, toString: () => `file://${projDir}` }, name: "crm_sample" }],
                textDocuments: [],
                getConfiguration: () => ({ get: (key, fallback) => (key === "executablePath" ? qiBin : fallback) }),
                onDidChangeConfiguration: () => disposable,
                onDidOpenTextDocument: () => disposable,
                onDidChangeTextDocument: () => disposable,
                onDidCloseTextDocument: () => disposable,
            },
            commands: {
                registerCommand: (id, fn) => {
                    commands.set(id, fn);
                    return disposable;
                },
            },
            debug: {
                registerDebugAdapterDescriptorFactory: () => disposable,
                registerDebugConfigurationProvider: () => disposable,
            },
            languages: {
                createDiagnosticCollection: () => ({ set() {}, clear() {}, delete() {}, dispose() {} }),
                registerCompletionItemProvider: () => disposable,
                registerHoverProvider: () => disposable,
                registerDefinitionProvider: () => disposable,
                registerReferenceProvider: () => disposable,
                registerRenameProvider: () => disposable,
            },
        };

        const extensionModule = { exports: {} };
        const sandbox = {
            module: extensionModule,
            exports: extensionModule.exports,
            require: (name) => (name === "vscode" ? vscode : require(name)),
            Buffer, process, setTimeout, clearTimeout, console,
        };
        vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "extension.js"), "utf8"), sandbox, { filename: "extension.js" });
        extensionModule.exports.activate({ subscriptions });

        assert.ok(commands.has("qi.replayGolden"));
        assert.ok(commands.has("qi.verifyCartridge"));

        const rep = await commands.get("qi.replayGolden")("golden.jsonl");
        assert.equal(rep.code, 0, `replay failed: ${rep.stderr}`);
        assert.match(rep.stdout, /3 matched, 0 changed, 0 error/);

        const ver = await commands.get("qi.verifyCartridge")("cartridge.envelope.json", "pub.hex");
        assert.equal(ver.code, 0, `verify failed: ${ver.stderr}`);
        assert.match(ver.stdout, /cartridge verified OK/);
        assert.ok(notifications.includes("info:Qi Replay succeeded"));
        assert.ok(notifications.includes("info:Qi Verify Cartridge succeeded"));
    } finally {
        for (const s of subscriptions) s.dispose();
        try {
            fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
        } catch {
            // Ignore transient Windows Defender/process handle lock during temp cleanup
        }
    }
});
