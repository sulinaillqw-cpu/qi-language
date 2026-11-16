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
        const other = { uri: { toString: () => "file:///tmp/qi-client-other.qi", scheme: "file" },
            version: 1, languageId: "qi", getText: () => "fun value() -> Int { return 1 }" };
        vscode.workspace.textDocuments.push(other);
        client.open.add(other.uri.toString());
        const rename = client.request("textDocument/rename", { ...params, newName: "renamed" });
        const renameId = sent.at(-1).id;
        other.version = 2;
        client.didChange(other);
        client.message({ id: renameId, result: { documentChanges: [] } });
        assert.equal(await rename, null);
    } finally { client.dispose(); }
});

test("rename WorkspaceEdit conversion verifies every affected open document version", () => {
    const target = "file:///tmp/rename-main.qi";
    const other = "file:///tmp/rename-model.qi";
    const uri = (value) => ({ toString: () => value });
    class WorkspaceEdit { constructor() { this.changes = new Map(); } set(target, edits) { this.changes.set(target.toString(), edits); } }
    class TextEdit { constructor(range, newText) { Object.assign(this, { range, newText }); } }
    class Range { constructor(...values) { this.values = values; } }
    const documents = [{ uri: uri(target), version: 3 }, { uri: uri(other), version: 7 }];
    const vscode = { WorkspaceEdit, TextEdit, Range, Uri: { parse: uri }, workspace: { textDocuments: documents } };
    const extensionModule = { exports: {} };
    const source = fs.readFileSync(path.join(__dirname, "..", "extension.js"), "utf8");
    vm.runInNewContext(`${source}\nmodule.exports.convertForTest = toWorkspaceEdit;`, {
        module: extensionModule, exports: extensionModule.exports,
        require: (name) => name === "vscode" ? vscode : require(name), Buffer, process, setTimeout, clearTimeout,
    });
    const range = { start: { line: 0, character: 4 }, end: { line: 0, character: 9 } };
    const result = { documentChanges: [
        { textDocument: { uri: target, version: 3 }, edits: [{ range, newText: "compute" }] },
        { textDocument: { uri: other, version: 7 }, edits: [{ range, newText: "compute" }] },
    ] };
    const convert = extensionModule.exports.convertForTest;
    assert.equal(convert(result).changes.size, 2);
    documents[1].version = 8;
    assert.equal(convert(result), undefined);
    documents.pop();
    result.documentChanges[1].textDocument.version = null;
    assert.equal(convert(result).changes.size, 2);
    documents.push({ uri: uri(other), version: 1 });
    assert.equal(convert(result), undefined);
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
    class TextEdit { constructor(range, newText) { Object.assign(this, { range, newText }); } }
    class WorkspaceEdit {
        constructor() { this.changes = new Map(); }
        set(target, edits) { this.changes.set(target.toString(), edits); }
        get(target) { return this.changes.get(target.toString()); }
    }
    const vscode = {
        Range, Diagnostic, CompletionItem, MarkdownString, Hover, Location, TextEdit, WorkspaceEdit,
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
            registerReferenceProvider: (_, provider) => { providers.references = provider; return disposable; },
            registerRenameProvider: (_, provider) => { providers.rename = provider; return disposable; },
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
        const references = await providers.references.provideReferences(document, position, { includeDeclaration: true });
        assert.equal(references.length, 2);
        const prepare = await providers.rename.prepareRename(document, position);
        assert.equal(prepare.placeholder, "helper");
        const renamed = await providers.rename.provideRenameEdits(document, position, "calculate");
        assert.equal(renamed.get(document.uri).length, 2);
        assert.ok(renamed.get(document.uri).every((edit) => edit.newText === "calculate"));

        const modelPath = path.join(root, "src", "model.qi");
        const modelDisk = "module model\nfun external(value: Int) -> Int { return value }\n";
        fs.writeFileSync(modelPath, modelDisk);
        const model = { uri: uri(pathToFileURL(modelPath).toString()), languageId: "qi", version: 9,
            text: "module model\n\nfun external(value: Int) -> Int { return value + 1 }\n", getText() { return this.text; } };
        vscode.workspace.textDocuments.push(model);
        callbacks.open(model);
        document.version = 3;
        document.text = "import model as lib\nfun main() { println(\"😀\" + int_to_string(lib.external(3))) }\n";
        callbacks.change({ document });
        const crossPosition = { line: 1, character: document.text.split("\n")[1].indexOf("external") };
        const crossReferences = await providers.references.provideReferences(document, crossPosition, { includeDeclaration: true });
        assert.equal(crossReferences.length, 2, messages.join("\n"));
        assert.ok(crossReferences.some((location) => fs.realpathSync.native(fileURLToPath(location.uri.toString())) === fs.realpathSync.native(modelPath)));
        const crossRename = await providers.rename.provideRenameEdits(document, crossPosition, "compute");
        assert.equal(crossRename.changes.size, 2, messages.join("\n"));
        assert.equal(crossRename.get(model.uri)[0].range.start.line, 2);
        assert.equal(crossRename.get(document.uri)[0].range.start.character, crossPosition.character);
        assert.equal(fs.readFileSync(modelPath, "utf8"), modelDisk);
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
