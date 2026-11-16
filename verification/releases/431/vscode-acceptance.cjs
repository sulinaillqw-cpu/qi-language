"use strict";

// Run inside the real VS Code extension host after installing the candidate VSIX.
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { performance } = require("node:perf_hooks");
const { spawnSync } = require("node:child_process");
const vscode = require("vscode");

const MAIN = "module app\nimport model as lib\nfun main() {\nprintln(\"😀\" + int_to_string(lib.compute(3)))\nlet action = lib.compute\nprintln(action(4))\n}\n";
const MODEL = "module model\n\nfun compute(value: Int) -> Int { return value + 2 }\n";
const DISK_MAIN = "fun main() { println(\"disk\") }\n";
const DISK_MODEL = "module model\nfun compute(value: Int) -> Int { return value }\n";
const delay = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

function requiredEnvironment(name) {
    assert(process.env[name], `Missing ${name}`);
    return path.resolve(process.env[name]);
}

function samePath(left, right) {
    return fs.realpathSync.native(left).toLowerCase() === fs.realpathSync.native(right).toLowerCase();
}

function fileIdentity(file) {
    const bytes = fs.readFileSync(file);
    return { path: file, bytes: bytes.length, sha256: crypto.createHash("sha256").update(bytes).digest("hex") };
}

function writeJson(file, value) {
    fs.writeFileSync(file, JSON.stringify(value, null, 2) + "\n", { encoding: "utf8", flag: "wx" });
}

async function waitFor(name, callback, timeout = 45000) {
    const started = performance.now();
    let lastError;
    while (performance.now() - started < timeout) {
        try {
            const result = await callback();
            if (result) return result;
        } catch (error) {
            lastError = error;
        }
        await delay(40);
    }
    throw new Error(`${name} timed out${lastError ? ` — ${lastError.message}` : ""}`);
}

function positionIn(document, context, token) {
    const text = document.getText();
    const contextOffset = text.indexOf(context);
    assert(contextOffset >= 0, `Context is missing: ${context}`);
    const tokenOffset = text.indexOf(token, contextOffset);
    assert(tokenOffset >= contextOffset && tokenOffset < contextOffset + context.length);
    return document.positionAt(tokenOffset);
}

function locationJson(location) {
    const range = location.range ?? location.targetSelectionRange;
    const uri = location.uri ?? location.targetUri;
    return { uri: uri.toString(), start: { line: range.start.line, character: range.start.character },
        end: { line: range.end.line, character: range.end.character } };
}

function expectedLocation(document, context, token) {
    const start = positionIn(document, context, token);
    return { uri: document.uri.toString(), start: { line: start.line, character: start.character },
        end: { line: start.line, character: start.character + token.length } };
}

async function replaceDocument(document, text) {
    const editor = await vscode.window.showTextDocument(document, { preview: false });
    const whole = new vscode.Range(document.positionAt(0), document.positionAt(document.getText().length));
    assert(await editor.edit((builder) => builder.replace(whole, text)), "Real editor rejected the document replacement");
    assert.equal(document.getText(), text);
    return editor;
}

function assertDiskUnchanged(root) {
    assert.equal(fs.readFileSync(path.join(root, "src/main.qi"), "utf8"), DISK_MAIN);
    assert.equal(fs.readFileSync(path.join(root, "src/model.qi"), "utf8"), DISK_MODEL);
}

function largeSource(functions) {
    const lines = [];
    for (let index = 0; index < functions; index++) {
        lines.push(`fun helper_${index}(value: Int) -> Int { return value + ${index} }`);
    }
    lines.push("fun main() {", "let current = 7", "println(current)", "}", "");
    return lines.join("\n");
}

exports.run = async function run() {
    const output = requiredEnvironment("QI_VSCODE431_OUTPUT");
    const root = requiredEnvironment("QI_VSCODE431_WORKSPACE");
    const installed = requiredEnvironment("QI_VSCODE431_EXTENSION");
    const executable = requiredEnvironment("QI_VSCODE431_CLI");
    const packageReceipt = requiredEnvironment("QI_VSCODE431_PACKAGE_RECEIPT");
    fs.mkdirSync(output, { recursive: true });
    const report = { requirements_version: 431, status: "running", started_utc: new Date().toISOString(),
        vscode_version: vscode.version, platform: process.platform, pid: process.pid, workspace: root,
        acceptance_profile: "isolated user-data and extensions directories supplied by the launcher",
        provider_implementation: "installed VSIX extension running in the real VS Code extension host", steps: [] };
    const mark = (name, evidence) => {
        const step = { name, status: "passed", utc: new Date().toISOString(), ...evidence };
        report.steps.push(step);
        fs.appendFileSync(path.join(output, "steps.jsonl"), JSON.stringify(step) + "\n");
        console.log(`QI431 ${name} passed`);
    };
    let diagnosticsSubscription;
    try {
        assert.equal(vscode.workspace.workspaceFolders.length, 1);
        assert(samePath(vscode.workspace.workspaceFolders[0].uri.fsPath, root));
        assert.equal(vscode.workspace.isTrusted, true, "Acceptance workspace must be trusted to run the installed extension");
        const receipt = JSON.parse(fs.readFileSync(packageReceipt, "utf8"));
        assert.equal(receipt.requirements_version, 431);
        assert.equal(receipt.status, "packaged");
        assert.equal(fileIdentity(executable).sha256, receipt.program.sha256);
        assert.equal(fileIdentity(receipt.editor.path).sha256, receipt.editor.sha256);
        let installedDescriptor;
        for (const source of receipt.editor_build.source_files) {
            const relative = source.path.replaceAll("\\", "/").split("/editors/vscode-qi/")[1];
            assert(relative && !relative.split("/").includes(".."), "Unexpected packaged extension input path");
            const installedPath = path.join(installed, ...relative.split("/"));
            const actual = fileIdentity(installedPath);
            if (relative === "package.json") {
                const originalPath = path.join(receipt.bundle_directory, "editors/vscode-qi/package.json");
                const originalIdentity = fileIdentity(originalPath);
                assert.equal(originalIdentity.bytes, source.bytes);
                assert.equal(originalIdentity.sha256, source.sha256);
                const original = JSON.parse(fs.readFileSync(originalPath, "utf8"));
                assert(!Object.hasOwn(original, "__metadata"), "Packaged descriptor unexpectedly contains installer metadata");
                const { __metadata, ...descriptor } = JSON.parse(fs.readFileSync(installedPath, "utf8"));
                assert.deepEqual(descriptor, original, "Installed descriptor changed beyond VS Code installer metadata");
                installedDescriptor = { packaged: originalIdentity, installed: actual,
                    comparison: "strict parsed descriptor equality after removing only the top-level __metadata property",
                    installer_metadata: __metadata ?? null };
            } else {
                assert.equal(actual.bytes, source.bytes);
                assert.equal(actual.sha256, source.sha256);
            }
        }
        const extension = vscode.extensions.getExtension("qi-local.qi-language");
        assert(extension, "Installed Qi extension was not discovered");
        assert.equal(extension.packageJSON.version, receipt.editor_build.version);
        assert(samePath(extension.extensionPath, installed), "VS Code loaded an unexpected extension directory");
        await vscode.workspace.getConfiguration("qi").update("executablePath", executable, vscode.ConfigurationTarget.Workspace);
        await vscode.workspace.getConfiguration("qi").update("traceServer", true, vscode.ConfigurationTarget.Workspace);
        await extension.activate();
        mark("installed_vsix_identity", { extension_id: extension.id, extension_path: extension.extensionPath,
            extension_version: extension.packageJSON.version, extension_mode: extension.extensionMode,
            checked_extension_files: receipt.editor_build.source_files.length,
            package_descriptor: installedDescriptor,
            package_receipt: fileIdentity(packageReceipt), cli: fileIdentity(executable), vsix: receipt.editor });

        const sourceDirectory = path.join(root, "src");
        fs.mkdirSync(sourceDirectory, { recursive: true });
        for (const [relative, content] of [["qi.toml", '[project]\nname = "qi431_editor_acceptance"\n'],
            ["src/main.qi", DISK_MAIN], ["src/model.qi", DISK_MODEL]]) {
            const target = path.join(root, relative);
            if (fs.existsSync(target)) assert.equal(fs.readFileSync(target, "utf8"), content, `Acceptance fixture already contains unexpected content ${target}`);
            else fs.writeFileSync(target, content, { encoding: "utf8", flag: "wx" });
        }
        const diagnosticEvents = [];
        diagnosticsSubscription = vscode.languages.onDidChangeDiagnostics((event) => {
            for (const uri of event.uris) {
                if (uri.fsPath.startsWith(root)) diagnosticEvents.push({ uri: uri.toString(), utc: new Date().toISOString(),
                    diagnostics: vscode.languages.getDiagnostics(uri).map((item) => ({ message: item.message,
                        start: { line: item.range.start.line, character: item.range.start.character },
                        end: { line: item.range.end.line, character: item.range.end.character } })) });
            }
        });
        const main = await vscode.workspace.openTextDocument(path.join(root, "src/main.qi"));
        const model = await vscode.workspace.openTextDocument(path.join(root, "src/model.qi"));
        assert.equal(main.languageId, "qi");
        assert.equal(model.languageId, "qi");
        await replaceDocument(model, MODEL);
        await replaceDocument(main, MAIN);
        assert(main.isDirty && model.isDirty);
        assertDiskUnchanged(root);

        const usage = positionIn(main, "lib.compute(3)", "compute");
        const definition = await waitFor("unsaved definition", async () => {
            const locations = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", main.uri, usage);
            return locations?.length === 1 && locationJson(locations[0]).start.line === 2 ? locations : undefined;
        });
        assert.deepEqual(locationJson(definition[0]), expectedLocation(model, "fun compute", "compute"));
        const hover = await vscode.commands.executeCommand("vscode.executeHoverProvider", main.uri, usage);
        const hoverText = hover.flatMap((item) => item.contents.map((content) => content.value ?? String(content))).join("\n");
        assert(hoverText.includes("Int"), `Expected typed hover, received ${hoverText}`);
        const completion = await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", main.uri, usage);
        assert(completion.items.some((item) => (item.label.label ?? item.label) === "compute"));
        const utf16Line = main.lineAt(usage.line).text;
        assert.equal(usage.character, utf16Line.indexOf("compute"));
        assert(utf16Line.includes("😀"));
        mark("real_editor_unsaved_navigation_utf16", { languages: [main.languageId, model.languageId],
            main_version: main.version, model_version: model.version, definition: locationJson(definition[0]),
            query_position: { line: usage.line, character: usage.character }, hover: hoverText,
            completion_items: completion.items.length, disk_sources_preserved: true });

        const broken = "fun main() {\n    println(\"😀\" + missing)\n}\n";
        await replaceDocument(main, broken);
        const expectedStart = broken.split("\n")[1].indexOf("missing");
        const diagnostic = await waitFor("UTF-16 diagnostic", async () => vscode.languages.getDiagnostics(main.uri).find((item) =>
            item.range.start.line === 1 && item.range.start.character === expectedStart && item.range.end.character === expectedStart + "missing".length));
        mark("real_editor_utf16_diagnostic", { document_version: main.version, message: diagnostic.message,
            start: { line: diagnostic.range.start.line, character: diagnostic.range.start.character },
            end: { line: diagnostic.range.end.line, character: diagnostic.range.end.character } });
        await replaceDocument(main, MAIN);
        const refs = await waitFor("cross-file references", async () => {
            const found = await vscode.commands.executeCommand("vscode.executeReferenceProvider", main.uri, usage);
            return found?.length === 3 ? found : undefined;
        });
        const expected = [expectedLocation(main, "lib.compute(3)", "compute"), expectedLocation(main, "let action = lib.compute", "compute"),
            expectedLocation(model, "fun compute", "compute")].map(JSON.stringify).sort();
        assert.deepEqual(refs.map(locationJson).map(JSON.stringify).sort(), expected);
        const prepared = await vscode.commands.executeCommand("vscode.prepareRename", main.uri, usage);
        assert.equal(prepared.placeholder, "compute");
        assert.equal(main.getText(prepared.range), "compute");
        const versions = { main: main.version, model: model.version };
        const edit = await vscode.commands.executeCommand("vscode.executeDocumentRenameProvider", main.uri, usage, "calculate");
        assert(edit instanceof vscode.WorkspaceEdit, "Real rename provider returned no WorkspaceEdit");
        assert.equal(edit.entries().length, 2);
        assert.equal(edit.entries().reduce((sum, [, edits]) => sum + edits.length, 0), 3);
        assert.deepEqual({ main: main.version, model: model.version }, versions);
        const edits = edit.entries().map(([uri, changes]) => ({ uri: uri.toString(), edits: changes.map((item) => ({
            start: { line: item.range.start.line, character: item.range.start.character },
            end: { line: item.range.end.line, character: item.range.end.character }, new_text: item.newText })) }));
        assert(await vscode.workspace.applyEdit(edit));
        const renamedMain = MAIN.replaceAll("compute", "calculate");
        const renamedModel = MODEL.replace("compute", "calculate");
        assert.equal(main.getText(), renamedMain);
        assert.equal(model.getText(), renamedModel);
        assert(main.version > versions.main && model.version > versions.model);
        assert(main.isDirty && model.isDirty);
        assertDiskUnchanged(root);
        const renamedUsage = positionIn(main, "lib.calculate(3)", "calculate");
        await waitFor("renamed reference analysis", async () => {
            const found = await vscode.commands.executeCommand("vscode.executeReferenceProvider", main.uri, renamedUsage);
            return found?.length === 3 ? found : undefined;
        });
        assert.equal(vscode.languages.getDiagnostics(main.uri).length, 0);
        mark("real_editor_cross_file_rename_apply", { references: refs.map(locationJson), prepared_placeholder: prepared.placeholder,
            versions_before: versions, versions_after: { main: main.version, model: model.version },
            workspace_edit: edits, disk_sources_preserved: true, diagnostics_after: 0 });

        const large = largeSource(50000);
        const editor = await replaceDocument(main, large);
        const current = positionIn(main, "println(current)", "current");
        let settled = false;
        const navigationStarted = performance.now();
        const pendingNavigation = vscode.commands.executeCommand("vscode.executeDefinitionProvider", main.uri, current)
            .then((result) => { settled = true; return result; }, (error) => { settled = true; throw error; });
        let beats = 0;
        let maxTimerGap = 0;
        let lastBeat = performance.now();
        const timer = setInterval(() => {
            const now = performance.now();
            maxTimerGap = Math.max(maxTimerGap, now - lastBeat);
            lastBeat = now;
            beats++;
        }, 5);
        let typingMilliseconds;
        let queryPendingBeforeType;
        try {
            await delay(35);
            queryPendingBeforeType = !settled;
            assert(queryPendingBeforeType, "Large analysis finished before concurrent input could be observed");
            const end = main.positionAt(main.getText().length);
            editor.selection = new vscode.Selection(end, end);
            const typed = "// typed through the actual VS Code input command\n";
            const started = performance.now();
            await vscode.commands.executeCommand("type", { text: typed });
            typingMilliseconds = performance.now() - started;
            assert(main.getText().endsWith(typed), "The real editor input command did not update the document");
            assert(typingMilliseconds < 2000, `Editor input stalled for ${typingMilliseconds}ms`);
            assert(beats >= 2, "Extension-host event loop heartbeat did not run during the pending navigation");
            await pendingNavigation;
        } finally {
            clearInterval(timer);
        }
        mark("real_editor_input_during_background_analysis", { functions: 50000, source_bytes: Buffer.byteLength(large),
            navigation_pending_before_type: queryPendingBeforeType, input_command: "type", input_ms: typingMilliseconds,
            heartbeat_count: beats, max_timer_gap_ms: maxTimerGap, navigation_elapsed_ms: performance.now() - navigationStarted,
            changed_document_version: main.version });

        await replaceDocument(main, renamedMain);
        await waitFor("restored latest analysis", async () => {
            const found = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", main.uri,
                positionIn(main, "lib.calculate(3)", "calculate"));
            return found?.length === 1 && locationJson(found[0]).start.line === 2 ? found : undefined;
        });
        assert.equal(vscode.languages.getDiagnostics(main.uri).length, 0);
        assert(await main.save());
        assert(await model.save());
        const checked = spawnSync(executable, ["check"], { cwd: root, encoding: "utf8", windowsHide: true, timeout: 45000 });
        fs.writeFileSync(path.join(output, "saved-project-check.stdout.log"), checked.stdout ?? "", { flag: "wx" });
        fs.writeFileSync(path.join(output, "saved-project-check.stderr.log"), checked.stderr ?? "", { flag: "wx" });
        assert.equal(checked.status, 0, checked.stderr ?? checked.error?.message);
        await vscode.window.showTextDocument(model, { viewColumn: vscode.ViewColumn.Two, preview: false });
        await vscode.window.showTextDocument(main, { viewColumn: vscode.ViewColumn.One, preview: false });
        mark("saved_cross_file_project_check", { exit_code: checked.status, main: fileIdentity(main.uri.fsPath), model: fileIdentity(model.uri.fsPath) });
        writeJson(path.join(output, "diagnostic-events.json"), { events: diagnosticEvents });
        report.status = "passed";
        report.completed_utc = new Date().toISOString();
        writeJson(path.join(output, "ready-for-screenshot.json"), { status: "ready", workspace: root,
            main: main.uri.toString(), model: model.uri.toString(), steps: report.steps.length });
        if (process.env.QI_VSCODE431_SCREENSHOT_SIGNAL) {
            const signal = path.resolve(process.env.QI_VSCODE431_SCREENSHOT_SIGNAL);
            await waitFor("root screenshot acknowledgement", async () => fs.existsSync(signal), 600000);
        }
        writeJson(path.join(output, "result.json"), report);
    } catch (error) {
        report.status = "failed";
        report.completed_utc = new Date().toISOString();
        report.error = { name: error.name, message: error.message, stack: error.stack };
        writeJson(path.join(output, "result.json"), report);
        throw error;
    } finally {
        diagnosticsSubscription?.dispose();
    }
};
