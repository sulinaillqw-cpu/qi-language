"use strict";

const vscode = require("vscode");
const { spawn } = require("node:child_process");

const MAX_HEADER = 8192;
const MAX_BODY = 8 * 1024 * 1024;

class QiClient {
    constructor(output, diagnostics) {
        this.output = output;
        this.diagnostics = diagnostics;
        this.pending = new Map();
        this.open = new Set();
        this.buffer = Buffer.alloc(0);
        this.sequence = 0;
        this.revision = 0;
        this.disposed = false;
    }

    trace(message) {
        if (!this.disposed && vscode.workspace.getConfiguration("qi").get("traceServer", false)) {
            this.output.appendLine(message);
        }
    }

    async start() {
        if (this.disposed) return false;
        const executable = vscode.workspace.getConfiguration("qi").get("executablePath", "qi");
        const folder = vscode.workspace.workspaceFolders?.[0];
        this.process = spawn(executable, ["lsp"], {
            cwd: folder?.uri.fsPath,
            windowsHide: true,
            stdio: ["pipe", "pipe", "pipe"],
        });
        this.process.stdout.on("data", (chunk) => this.receive(chunk));
        this.process.stderr.on("data", (chunk) => {
            if (!this.disposed) this.output.append(chunk.toString("utf8"));
        });
        this.process.stdin.on("error", (error) => this.fail(error));
        this.process.on("error", (error) => this.fail(error));
        this.process.on("exit", (code) => this.fail(new Error(`qi lsp exited with code ${code}`)));
        const result = await this.request("initialize", {
            processId: process.pid,
            rootUri: folder?.uri.toString() ?? null,
            workspaceFolders: folder ? [{ uri: folder.uri.toString(), name: folder.name }] : null,
            capabilities: { general: { positionEncodings: ["utf-16"] } },
        });
        if (this.disposed) return false;
        if (result.capabilities?.positionEncoding !== "utf-16") {
            throw new Error("qi lsp must use UTF-16 positions");
        }
        this.notify("initialized", {});
        this.trace("qi lsp initialized");
        for (const document of vscode.workspace.textDocuments) this.didOpen(document);
    }

    write(message) {
        if (this.disposed || !this.process || !this.process.stdin.writable) {
            throw new Error("Qi language server is unavailable");
        }
        const body = Buffer.from(JSON.stringify(message), "utf8");
        if (body.length > MAX_BODY) throw new Error("Qi LSP message exceeds 8 MiB");
        this.process.stdin.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, "ascii"), body]));
        this.trace(`send ${message.method ?? "response"}`);
    }

    notify(method, params) {
        this.write({ jsonrpc: "2.0", method, params });
    }

    request(method, params, token) {
        if (this.disposed) return Promise.reject(new Error("Qi language server stopped"));
        return new Promise((resolve, reject) => {
            const id = ++this.sequence;
            const uri = params?.textDocument?.uri;
            const requestedDocument = vscode.workspace.textDocuments.find((document) => document.uri.toString() === uri);
            const requestedVersion = requestedDocument?.version;
            const snapshotRevision = ["textDocument/references", "textDocument/prepareRename", "textDocument/rename"].includes(method) ? this.revision : undefined;
            const timer = setTimeout(() => {
                this.pending.delete(id);
                cancellation?.dispose();
                try { this.notify("$/cancelRequest", { id }); } catch (_) { /* process already closed */ }
                reject(new Error(`Qi request timed out: ${method}`));
            }, 30000);
            let cancellation;
            const finish = (callback, value) => {
                clearTimeout(timer);
                cancellation?.dispose();
                this.pending.delete(id);
                callback(value);
            };
            this.pending.set(id, {
                resolve: (value) => {
                    const current = vscode.workspace.textDocuments.find((document) => document.uri.toString() === uri);
                    const stale = (requestedVersion !== undefined &&
                        (!this.open.has(uri) || current?.version !== requestedVersion)) ||
                        (snapshotRevision !== undefined && snapshotRevision !== this.revision);
                    finish(resolve, stale ? null : value);
                },
                reject: (error) => finish(reject, error),
            });
            cancellation = token?.onCancellationRequested(() => {
                try { this.notify("$/cancelRequest", { id }); } catch (_) { /* process already closed */ }
                finish(resolve, null);
            });
            if (token?.isCancellationRequested) {
                finish(resolve, null);
                return;
            }
            try { this.write({ jsonrpc: "2.0", id, method, params }); }
            catch (error) { finish(reject, error); }
        });
    }

    receive(chunk) {
        if (this.disposed) return;
        try {
            if (this.buffer.length + chunk.length > MAX_BODY + MAX_HEADER) throw new Error("Qi server frame exceeds client bounds");
            this.buffer = Buffer.concat([this.buffer, chunk]);
            while (this.buffer.length > 0) {
                const headerEnd = this.buffer.indexOf("\r\n\r\n");
                if (headerEnd < 0) {
                    if (this.buffer.length > MAX_HEADER) throw new Error("Qi server header exceeds 8 KiB");
                    return;
                }
                if (headerEnd + 4 > MAX_HEADER) throw new Error("Qi server header exceeds 8 KiB");
                const headers = this.buffer.subarray(0, headerEnd).toString("ascii").split("\r\n");
                const lengths = headers.map((line) => /^Content-Length:\s*(\d+)\s*$/i.exec(line)).filter(Boolean);
                if (lengths.length !== 1) throw new Error("Qi server Content-Length is invalid");
                const length = Number(lengths[0][1]);
                if (!Number.isSafeInteger(length) || length > MAX_BODY) throw new Error("Qi server body exceeds 8 MiB");
                const end = headerEnd + 4 + length;
                if (this.buffer.length < end) return;
                const message = JSON.parse(this.buffer.subarray(headerEnd + 4, end).toString("utf8"));
                this.buffer = this.buffer.subarray(end);
                this.message(message);
            }
        } catch (error) { this.fail(error); }
    }

    message(message) {
        if (this.disposed) return;
        this.trace(`receive ${message.method ?? "response"}`);
        if (Object.prototype.hasOwnProperty.call(message, "id")) {
            const pending = this.pending.get(message.id);
            if (message.error?.code === -32800 || message.error?.code === -32801) pending?.resolve(null);
            else if (message.error) pending?.reject(new Error(message.error.message));
            else pending?.resolve(message.result);
            return;
        }
        if (message.method !== "textDocument/publishDiagnostics") return;
        const params = message.params;
        const uri = vscode.Uri.parse(params.uri);
        const document = vscode.workspace.textDocuments.find((document) => document.uri.toString() === uri.toString());
        if (Number.isInteger(params.version) &&
            (!this.open.has(uri.toString()) || !document || document.version !== params.version)) return;
        const diagnostics = params.diagnostics.map((item) => {
            const diagnostic = new vscode.Diagnostic(toRange(item.range), item.message, Math.max(0, (item.severity ?? 1) - 1));
            diagnostic.source = item.source ?? "qi";
            diagnostic.code = item.code;
            return diagnostic;
        });
        this.diagnostics.set(uri, diagnostics);
    }

    didOpen(document) {
        if (this.disposed || document.languageId !== "qi" || document.uri.scheme !== "file") return;
        const uri = document.uri.toString();
        if (this.open.has(uri)) return;
        this.notify("textDocument/didOpen", { textDocument: { uri, languageId: "qi", version: document.version, text: document.getText() } });
        this.open.add(uri);
        this.revision++;
    }

    didChange(document) {
        if (this.disposed || document.languageId !== "qi" || document.uri.scheme !== "file") return;
        if (!this.open.has(document.uri.toString())) { this.didOpen(document); return; }
        this.notify("textDocument/didChange", { textDocument: { uri: document.uri.toString(), version: document.version }, contentChanges: [{ text: document.getText() }] });
        this.revision++;
    }

    didClose(document) {
        if (this.disposed) return;
        const uri = document.uri.toString();
        if (!this.open.delete(uri)) return;
        this.revision++;
        this.notify("textDocument/didClose", { textDocument: { uri } });
        this.diagnostics.delete(document.uri);
    }

    fail(error) {
        if (this.disposed) return;
        this.output.appendLine(String(error.message ?? error));
        this.dispose();
    }

    dispose() {
        if (this.disposed) return;
        this.disposed = true;
        for (const pending of this.pending.values()) pending.reject(new Error("Qi language server stopped"));
        this.pending.clear();
        this.open.clear();
        this.buffer = Buffer.alloc(0);
        this.process?.kill();
        this.diagnostics.clear();
    }
}

function toRange(range) {
    return new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character);
}

function toWorkspaceEdit(result) {
    if (!result?.documentChanges) return undefined;
    const edit = new vscode.WorkspaceEdit();
    for (const change of result.documentChanges) {
        const uri = vscode.Uri.parse(change.textDocument.uri);
        const document = vscode.workspace.textDocuments.find((document) => document.uri.toString() === uri.toString());
        if (change.textDocument.version === null ? document !== undefined : document?.version !== change.textDocument.version) {
            return undefined;
        }
        edit.set(uri, change.edits.map((item) => new vscode.TextEdit(toRange(item.range), item.newText)));
    }
    return edit;
}

function activate(context) {
    const output = vscode.window.createOutputChannel("Qi Language Server");
    const diagnostics = vscode.languages.createDiagnosticCollection("qi");
    let client;
    let ready;
    let disposed = false;
    const restart = () => {
        if (disposed) return;
        client?.dispose();
        const next = new QiClient(output, diagnostics);
        client = next;
        ready = next.start().catch((error) => { next.fail(error); return false; });
    };
    const withClient = async (callback) => {
        const active = client;
        try {
            await ready;
            if (disposed || !active || active !== client || active.disposed) return undefined;
            const result = await callback(active);
            return !disposed && active === client && !active.disposed ? result : undefined;
        } catch (error) {
            if (!disposed && active && active === client && !active.disposed) {
                output.appendLine(String(error.message ?? error));
            }
            return undefined;
        }
    };
    const selector = { language: "qi", scheme: "file" };
    const params = (document, position) => ({ textDocument: { uri: document.uri.toString() }, position: { line: position.line, character: position.character } });
    // Own the related resources together so VS Code's subscription disposal
    // order cannot release diagnostics or output before the client stops.
    context.subscriptions.push({ dispose() {
        if (disposed) return;
        disposed = true;
        client?.dispose();
        diagnostics.dispose();
        output.dispose();
    } });
    const runQiCliCommand = (cliArgs, label) => new Promise((resolve) => {
        const executable = vscode.workspace.getConfiguration("qi").get("executablePath", "qi");
        const folder = vscode.workspace.workspaceFolders?.[0];
        const cwd = folder?.uri.fsPath;
        if (typeof output.show === "function") output.show(true);
        output.appendLine(`\n=== ${label}: ${executable} ${cliArgs.join(" ")} ===`);
        const proc = spawn(executable, cliArgs, { cwd, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
        let stdout = "";
        let stderr = "";
        proc.stdout?.on("data", (chunk) => {
            const text = chunk.toString("utf8");
            stdout += text;
            output.append(text);
        });
        proc.stderr?.on("data", (chunk) => {
            const text = chunk.toString("utf8");
            stderr += text;
            output.append(text);
        });
        proc.on("error", (err) => {
            output.appendLine(String(err.message ?? err));
            resolve({ code: -1, stdout, stderr: String(err.message ?? err) });
        });
        proc.on("close", (code) => {
            const exitCode = code ?? -1;
            if (exitCode === 0) {
                vscode.window.showInformationMessage?.(`${label} succeeded`);
            } else {
                vscode.window.showErrorMessage?.(`${label} failed (exit ${exitCode}); see Qi output channel`);
            }
            resolve({ code: exitCode, stdout, stderr });
        });
    });

    context.subscriptions.push(vscode.commands.registerCommand("qi.restartLanguageServer", restart));
    context.subscriptions.push(vscode.commands.registerCommand("qi.replayGolden", async (datasetPath) => {
        const dataset = typeof datasetPath === "string" && datasetPath.trim()
            ? datasetPath.trim()
            : await vscode.window.showInputBox?.({
                prompt: "Golden JSONL dataset path (relative to workspace root)",
                value: "golden.jsonl",
            });
        if (!dataset) return undefined;
        return runQiCliCommand(["replay", "--dataset", dataset], "Qi Replay");
    }));
    context.subscriptions.push(vscode.commands.registerCommand("qi.verifyCartridge", async (envelopePath, publicKeySpec) => {
        const envelope = typeof envelopePath === "string" && envelopePath.trim()
            ? envelopePath.trim()
            : await vscode.window.showInputBox?.({
                prompt: "Signed cartridge envelope JSON path",
                value: "cartridge.envelope.json",
            });
        if (!envelope) return undefined;
        const pubKey = typeof publicKeySpec === "string" && publicKeySpec.trim()
            ? publicKeySpec.trim()
            : await vscode.window.showInputBox?.({
                prompt: "Trusted Ed25519 public key file path or 64-char hex",
                value: "pub.hex",
            });
        if (!pubKey) return undefined;
        return runQiCliCommand(["cartridge", "verify", "--envelope", envelope, "--public-key", pubKey], "Qi Verify Cartridge");
    }));
    context.subscriptions.push(vscode.debug.registerDebugAdapterDescriptorFactory("qi", {
        createDebugAdapterDescriptor(session) {
            const executable = vscode.workspace.getConfiguration("qi").get("executablePath", "qi");
            const cwd = session.configuration.project ?? session.workspaceFolder?.uri.fsPath;
            return new vscode.DebugAdapterExecutable(executable, ["dap"], cwd ? { cwd } : undefined);
        },
    }));
    context.subscriptions.push(vscode.debug.registerDebugConfigurationProvider("qi", {
        resolveDebugConfiguration(folder, configuration) {
            if (!configuration.type && !configuration.request) {
                configuration.type = "qi";
                configuration.request = "launch";
                configuration.name = "Debug Qi project";
            }
            configuration.project ??= folder?.uri.fsPath;
            configuration.stopOnEntry ??= true;
            return configuration;
        },
    }));
    context.subscriptions.push(vscode.workspace.onDidChangeConfiguration((event) => { if (event.affectsConfiguration("qi.executablePath")) restart(); }));
    context.subscriptions.push(vscode.workspace.onDidOpenTextDocument((document) => { void withClient((active) => active.didOpen(document)); }));
    context.subscriptions.push(vscode.workspace.onDidChangeTextDocument((event) => { void withClient((active) => active.didChange(event.document)); }));
    context.subscriptions.push(vscode.workspace.onDidCloseTextDocument((document) => { void withClient((active) => active.didClose(document)); }));
    context.subscriptions.push(vscode.languages.registerCompletionItemProvider(selector, {
        provideCompletionItems(document, position, token) {
            return withClient(async (active) => {
                const result = await active.request("textDocument/completion", params(document, position), token);
                return result?.items.map((item) => {
                    const completion = new vscode.CompletionItem(item.label, Math.max(0, (item.kind ?? 1) - 1));
                    completion.detail = item.detail;
                    completion.insertText = item.insertText ?? item.label;
                    if (item.documentation) {
                        const docValue = typeof item.documentation === "string"
                            ? item.documentation
                            : item.documentation.value;
                        if (typeof docValue === "string" && docValue.length > 0) {
                            const md = new vscode.MarkdownString(docValue);
                            if (md.value === undefined) md.value = docValue;
                            completion.documentation = md;
                        }
                    }
                    return completion;
                });
            });
        },
    }, "."));
    context.subscriptions.push(vscode.languages.registerHoverProvider(selector, {
        provideHover(document, position, token) {
            return withClient(async (active) => {
                const result = await active.request("textDocument/hover", params(document, position), token);
                if (!result?.contents) return undefined;
                const content = new vscode.MarkdownString();
                if (result.contents.kind === "markdown" && typeof result.contents.value === "string") {
                    if (typeof content.appendMarkdown === "function") {
                        content.appendMarkdown(result.contents.value);
                    } else {
                        content.value = result.contents.value;
                    }
                } else {
                    content.appendCodeblock(result.contents.value ?? String(result.contents), "qi");
                }
                return new vscode.Hover(content);
            });
        },
    }));
    context.subscriptions.push(vscode.languages.registerDefinitionProvider(selector, {
        provideDefinition(document, position, token) {
            return withClient(async (active) => {
                const result = await active.request("textDocument/definition", params(document, position), token);
                return result?.map((location) => new vscode.Location(vscode.Uri.parse(location.uri), toRange(location.range)));
            });
        },
    }));
    context.subscriptions.push(vscode.languages.registerReferenceProvider(selector, {
        provideReferences(document, position, context, token) {
            return withClient(async (active) => {
                const result = await active.request("textDocument/references", {
                    ...params(document, position), context: { includeDeclaration: context.includeDeclaration },
                }, token);
                return result?.map((location) => new vscode.Location(vscode.Uri.parse(location.uri), toRange(location.range)));
            });
        },
    }));
    context.subscriptions.push(vscode.languages.registerRenameProvider(selector, {
        prepareRename(document, position, token) {
            return withClient(async (active) => {
                const result = await active.request("textDocument/prepareRename", params(document, position), token);
                return result ? { range: toRange(result.range), placeholder: result.placeholder } : undefined;
            });
        },
        provideRenameEdits(document, position, newName, token) {
            return withClient(async (active) => toWorkspaceEdit(await active.request("textDocument/rename", {
                ...params(document, position), newName,
            }, token)));
        },
    }));
    if (typeof vscode.languages.registerDocumentFormattingEditProvider === "function") {
        context.subscriptions.push(vscode.languages.registerDocumentFormattingEditProvider(selector, {
            provideDocumentFormattingEdits(document, options, token) {
                return withClient(async (active) => {
                    const result = await active.request("textDocument/formatting", {
                        textDocument: { uri: document.uri.toString() },
                        options: { tabSize: options?.tabSize ?? 4, insertSpaces: options?.insertSpaces ?? true },
                    }, token);
                    return result?.map((edit) => vscode.TextEdit.replace(toRange(edit.range), edit.newText));
                });
            },
        }));
    }
    if (typeof vscode.languages.registerCodeActionsProvider === "function") {
        context.subscriptions.push(vscode.languages.registerCodeActionsProvider(selector, {
            provideCodeActions(document, range, actionContext, token) {
                return withClient(async (active) => {
                    const diagnostics = (actionContext?.diagnostics ?? []).map((d) => ({
                        range: {
                            start: { line: d.range.start.line, character: d.range.start.character },
                            end: { line: d.range.end.line, character: d.range.end.character },
                        },
                        message: d.message,
                        code: d.code,
                        source: d.source,
                    }));
                    const result = await active.request("textDocument/codeAction", {
                        textDocument: { uri: document.uri.toString() },
                        range: {
                            start: { line: range.start.line, character: range.start.character },
                            end: { line: range.end.line, character: range.end.character },
                        },
                        context: { diagnostics },
                    }, token);
                    if (!Array.isArray(result)) return [];
                    return result.map((item) => {
                        const action = typeof vscode.CodeAction === "function"
                            ? new vscode.CodeAction(item.title, vscode.CodeActionKind?.QuickFix)
                            : { title: item.title, kind: item.kind };
                        action.isPreferred = Boolean(item.isPreferred);
                        if (item.edit?.changes && typeof vscode.WorkspaceEdit === "function") {
                            const wsEdit = new vscode.WorkspaceEdit();
                            for (const [uriStr, edits] of Object.entries(item.edit.changes)) {
                                wsEdit.set(
                                    vscode.Uri.parse(uriStr),
                                    edits.map((e) => new vscode.TextEdit(toRange(e.range), e.newText)),
                                );
                            }
                            action.edit = wsEdit;
                        }
                        return action;
                    });
                });
            },
        }));
    }
    if (typeof vscode.languages.registerInlayHintsProvider === "function") {
        context.subscriptions.push(vscode.languages.registerInlayHintsProvider(selector, {
            provideInlayHints(document, range, token) {
                return withClient(async (active) => {
                    const result = await active.request("textDocument/inlayHint", {
                        textDocument: { uri: document.uri.toString() },
                        range: {
                            start: { line: range.start.line, character: range.start.character },
                            end: { line: range.end.line, character: range.end.character },
                        },
                    }, token);
                    if (!Array.isArray(result)) return [];
                    return result.map((item) => {
                        const pos = new vscode.Position(item.position.line, item.position.character);
                        const hint = typeof vscode.InlayHint === "function"
                            ? new vscode.InlayHint(pos, item.label, vscode.InlayHintKind?.Type)
                            : { position: pos, label: item.label, kind: item.kind };
                        hint.paddingLeft = Boolean(item.paddingLeft);
                        hint.paddingRight = Boolean(item.paddingRight);
                        return hint;
                    });
                });
            },
        }));
    }
    restart();
}

module.exports = { activate };
