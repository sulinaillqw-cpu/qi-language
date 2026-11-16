"use strict";

// Exercise the actual extension client against a real qi lsp subprocess. The
// VS Code API surface is represented by small test doubles, without an editor.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const vm = require("node:vm");
const childProcess = require("node:child_process");
const { pathToFileURL, fileURLToPath } = require("node:url");

const executable = process.env.QI_TEST_BIN;

test("VS Code client discards changed and closed document responses and handles cancellation", async () => {
    const target = "file:///tmp/qi-client-version.qi";
    const document = { uri: { toString: () => target }, version: 1 };
    const sent = [];
    const published = [];
    const vscode = {
        workspace: { textDocuments: [document], getConfiguration: () => ({ get: (_, fallback) => fallback }) },
        Uri: { parse: (value) => ({ toString: () => value }) },
    };
    const extensionModule = { exports: {} };
    const sandbox = {
        module: extensionModule, exports: extensionModule.exports,
        require: (name) => name === "vscode" ? vscode : require(name),
        Buffer, process, setTimeout, clearTimeout, console,
    };
    const source = fs.readFileSync(path.join(__dirname, "..", "extension.js"), "utf8");
    vm.runInNewContext(`${source}\nmodule.exports.QiClientForTest = QiClient;`, sandbox);
    const client = new extensionModule.exports.QiClientForTest({ appendLine() {} }, {
        set: (_, values) => published.push(values), clear() {},
    });
    client.process = { stdin: { writable: true, write(frame) {
        const headerEnd = frame.indexOf("\r\n\r\n");
        sent.push(JSON.parse(frame.subarray(headerEnd + 4).toString("utf8")));
    } }, kill() {} };
    client.open.add(target);
    const params = { textDocument: { uri: target }, position: { line: 0, character: 0 } };
    try {
        const changed = client.request("textDocument/definition", params);
        document.version = 2;
        client.message({ id: sent.at(-1).id, result: [{ uri: target, range: {} }] });
        assert.equal(await changed, null);
        client.message({ method: "textDocument/publishDiagnostics", params: {
            uri: target, version: 1, diagnostics: [{ message: "obsolete" }],
        } });
        assert.equal(published.length, 0);
        const superseded = client.request("textDocument/definition", params);
        client.message({ id: sent.at(-1).id, error: { code: -32801, message: "document content changed" } });
        assert.equal(await superseded, null);
        const closed = client.request("textDocument/definition", params);
        client.open.delete(target);
        client.message({ id: sent.at(-1).id, result: [] });
        assert.equal(await closed, null);
        client.message({ method: "textDocument/publishDiagnostics", params: {
            uri: target, version: 2, diagnostics: [{ message: "closed document" }],
        } });
        assert.equal(published.length, 0);
        client.open.add(target);
        let cancel;
        const cancelled = client.request("textDocument/definition", params, {
            onCancellationRequested(callback) { cancel = callback; return { dispose() {} }; },
            isCancellationRequested: false,
        });
        cancel();
        assert.equal(await cancelled, null);
        assert.equal(sent.at(-1).method, "$/cancelRequest");
        assert.equal(client.pending.size, 0);
    } finally { client.dispose(); }
});

async function until(check, description) {
    const deadline = Date.now() + 10000;
    while (!check()) {
        assert.ok(Date.now() < deadline, description);
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
}

test("VS Code client synchronizes unsaved text and uses real Qi editor responses", { skip: !executable }, async () => {
    const parent = fs.realpathSync.native(os.tmpdir());
    const root = fs.realpathSync.native(fs.mkdtempSync(path.join(parent, "qi-vscode-client-")));
    fs.mkdirSync(path.join(root, "src"));
    fs.writeFileSync(path.join(root, "qi.toml"), '[project]\nname = "vscode_client"\n');
    const sourcePath = path.join(root, "src", "main.qi");
    const diskSource = 'fun main() {\n    println("disk")\n}\n';
    fs.writeFileSync(sourcePath, diskSource);
    const callbacks = {};
    const providers = {};
    const messages = [];
    const published = new Map();
    const closed = new Set();
    const subscriptions = [];
    const children = [];
    const disposable = { dispose() {} };
    const uri = (text) => ({ toString: () => new URL(text).toString(), fsPath: fileURLToPath(text), scheme: "file" });
    const document = {
        uri: uri(pathToFileURL(sourcePath).toString()), languageId: "qi", version: 1,
        text: 'fun main() {\n    println("😀" + missing)\n}\n',
        getText() { return this.text; },
    };
    class Range { constructor(startLine, startCharacter, endLine, endCharacter) { this.start = { line: startLine, character: startCharacter }; this.end = { line: endLine, character: endCharacter }; } }
    class Diagnostic { constructor(range, message, severity) { Object.assign(this, { range, message, severity }); } }
    class CompletionItem { constructor(label, kind) { Object.assign(this, { label, kind }); } }
    class MarkdownString { appendCodeblock(value) { this.value = value; return this; } }
    class Hover { constructor(contents) { this.contents = contents; } }
    class Location { constructor(uri, range) { Object.assign(this, { uri, range }); } }
    const vscode = {
        Range, Diagnostic, CompletionItem, MarkdownString, Hover, Location,
        Uri: { parse: uri },
        window: { createOutputChannel: () => ({ append: (value) => messages.push(value), appendLine: (value) => messages.push(value), dispose() {} }) },
        workspace: {
            workspaceFolders: [{ uri: uri(pathToFileURL(root).toString()), name: "fixture" }],
            textDocuments: [document],
            getConfiguration: () => ({ get: (name, fallback) => name === "executablePath" ? executable : fallback }),
            onDidChangeConfiguration: (callback) => { callbacks.configuration = callback; return disposable; },
            onDidOpenTextDocument: (callback) => { callbacks.open = callback; return disposable; },
            onDidChangeTextDocument: (callback) => { callbacks.change = callback; return disposable; },
            onDidCloseTextDocument: (callback) => { callbacks.close = callback; return disposable; },
        },
        commands: { registerCommand: (_, callback) => { callbacks.restart = callback; return disposable; } },
        debug: {
            registerDebugAdapterDescriptorFactory: (_, factory) => { providers.debug = factory; return disposable; },
            registerDebugConfigurationProvider: (_, provider) => { providers.debugConfiguration = provider; return disposable; },
        },
        languages: {
            createDiagnosticCollection: () => ({
                set: (target, values) => published.set(target.toString(), values),
                delete: (target) => { closed.add(target.toString()); published.delete(target.toString()); }, clear: () => published.clear(), dispose() {},
            }),
            registerCompletionItemProvider: (_, provider) => { providers.completion = provider; return disposable; },
            registerHoverProvider: (_, provider) => { providers.hover = provider; return disposable; },
            registerDefinitionProvider: (_, provider) => { providers.definition = provider; return disposable; },
        },
    };
    const extensionModule = { exports: {} };
    const sandbox = {
        module: extensionModule, exports: extensionModule.exports,
        require: (name) => {
            if (name === "vscode") return vscode;
            if (name === "node:child_process") return {
                spawn: (...args) => {
                    const child = childProcess.spawn(...args);
                    children.push(child);
                    return child;
                },
            };
            return require(name);
        },
        Buffer, process, setTimeout, clearTimeout, console,
    };
    try {
        vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "extension.js"), "utf8"), sandbox, { filename: "extension.js" });
        extensionModule.exports.activate({ subscriptions });
        await until(() => published.get(document.uri.toString())?.some((diagnostic) => diagnostic.code === "QI4101"), `expected real compiler diagnostic, log=${messages.join("\n")}`);
        const diagnostic = published.get(document.uri.toString())[0];
        assert.equal(diagnostic.range.start.character, '    println("😀" + '.length);
        assert.equal(fs.readFileSync(sourcePath, "utf8"), diskSource);
        document.version = 2;
        document.text = "fun helper(value: Int) -> Int {\n    return value + 1\n}\nfun main() {\n    println(helper(4))\n}\n";
        callbacks.change({ document });
        await until(() => published.get(document.uri.toString())?.length === 0, "overlay edit should clear compiler diagnostics");
        const position = { line: 4, character: 15 };
        const completion = await providers.completion.provideCompletionItems(document, position);
        assert.ok(completion.some((item) => item.label === "helper"));
        const hover = await providers.hover.provideHover(document, position);
        assert.match(hover.contents.value, /fun helper\(value: Int\) -> Int/);
        const definitions = await providers.definition.provideDefinition(document, position);
        const actualDefinitionPath = fs.realpathSync.native(fileURLToPath(definitions[0].uri.toString()));
        const expectedDefinitionPath = fs.realpathSync.native(sourcePath);
        assert.equal(process.platform === "win32" ? actualDefinitionPath.toLowerCase() : actualDefinitionPath,
            process.platform === "win32" ? expectedDefinitionPath.toLowerCase() : expectedDefinitionPath);
        assert.equal(definitions[0].range.start.line, 0);
        callbacks.close(document);
        // The client deletes its collection entry, and the server can then
        // acknowledge the close with an empty diagnostics publication.
        await until(() => closed.has(document.uri.toString()) && (published.get(document.uri.toString())?.length ?? 0) === 0,
            "close should clear diagnostics");
        assert.equal(fs.readFileSync(sourcePath, "utf8"), diskSource);
    } finally {
        for (const subscription of subscriptions) subscription.dispose();
        await until(() => children.every((child) => child.exitCode !== null || child.signalCode !== null), "language server process should stop before temporary directory cleanup");
        // Only remove the specific temporary direct child created by this test.
        if (fs.realpathSync.native(root) === root && path.dirname(root) === parent) fs.rmSync(root, { recursive: true, force: true });
    }
});
