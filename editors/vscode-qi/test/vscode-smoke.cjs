"use strict";

// VS Code's --extensionTestsPath loads this file inside a real extension host.
const vscode = require("vscode");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

async function until(check, description) {
    const deadline = Date.now() + 20000;
    while (!check()) {
        assert.ok(Date.now() < deadline, description);
        await new Promise((resolve) => setTimeout(resolve, 20));
    }
}

function sameFile(actual, expected) {
    const left = fs.realpathSync(actual);
    const right = fs.realpathSync(expected);
    assert.equal(process.platform === "win32" ? left.toLowerCase() : left,
        process.platform === "win32" ? right.toLowerCase() : right);
}

async function replace(document, text) {
    const edit = new vscode.WorkspaceEdit();
    edit.replace(document.uri, new vscode.Range(document.positionAt(0), document.positionAt(document.getText().length)), text);
    assert.equal(await vscode.workspace.applyEdit(edit), true);
}

exports.run = async function run() {
    const started = Date.now();
    const folder = vscode.workspace.workspaceFolders?.[0];
    assert.ok(folder, "the smoke test needs an isolated Qi workspace");
    const resultPath = process.env.QI_VSCODE_SMOKE_RESULT ?? path.join(folder.uri.fsPath, "smoke-result.json");
    const sourcePath = path.join(folder.uri.fsPath, "src", "main.qi");
    const original = fs.readFileSync(sourcePath, "utf8");
    const subscriptions = [];
    let session;
    const debugMessages = [];
    let terminated = false;
    try {
        const extension = vscode.extensions.getExtension("qi-local.qi-language");
        assert.ok(extension, "the actual Qi extension must be discovered");
        await extension.activate();
        assert.equal(extension.isActive, true);
        const document = await vscode.workspace.openTextDocument(sourcePath);
        assert.equal(document.languageId, "qi");
        await replace(document, 'fun main() {\n    println("😀" + missing)\n}\n');
        await until(() => vscode.languages.getDiagnostics(document.uri).some((diagnostic) => diagnostic.code === "QI4101"), "real editor diagnostics should include QI4101");
        const diagnostic = vscode.languages.getDiagnostics(document.uri).find((diagnostic) => diagnostic.code === "QI4101");
        assert.equal(diagnostic.range.start.character, '    println("😀" + '.length);
        assert.equal(fs.readFileSync(sourcePath, "utf8"), original);
        await replace(document, original);
        await until(() => vscode.languages.getDiagnostics(document.uri).length === 0, "fixed overlay should clear diagnostics");
        const position = new vscode.Position(4, 15);
        const completions = await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", document.uri, position);
        assert.ok(completions.items.some((item) => (typeof item.label === "string" ? item.label : item.label.label) === "helper"));
        const hovers = await vscode.commands.executeCommand("vscode.executeHoverProvider", document.uri, position);
        assert.ok(hovers.some((hover) => hover.contents.some((content) => String(content.value ?? content).includes("fun helper(value: Int) -> Int"))));
        const definitions = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", document.uri, position);
        assert.ok(definitions.length > 0);
        sameFile((definitions[0].uri ?? definitions[0].targetUri).fsPath, sourcePath);
        assert.equal(fs.readFileSync(sourcePath, "utf8"), original);
        // Saving the isolated test fixture avoids dirty-document prompts when
        // the test host opens a debug session. Production files are untouched.
        await document.save();
        assert.ok(extension.packageJSON.contributes.debuggers.some((debuggerContribution) => debuggerContribution.type === "qi"));
        subscriptions.push(vscode.debug.registerDebugAdapterTrackerFactory("qi", {
            createDebugAdapterTracker() { return { onDidSendMessage: (message) => debugMessages.push(message) }; },
        }));
        subscriptions.push(vscode.debug.onDidStartDebugSession((startedSession) => { if (startedSession.type === "qi") session = startedSession; }));
        subscriptions.push(vscode.debug.onDidTerminateDebugSession((endedSession) => { if (endedSession === session) terminated = true; }));
        assert.equal(await vscode.debug.startDebugging(folder, { type: "qi", request: "launch", name: "Qi isolated smoke", project: folder.uri.fsPath, stopOnEntry: true }), true);
        await until(() => session && debugMessages.some((message) => message.event === "stopped" && message.body.reason === "entry"), "real debugger should stop on entry");
        const threads = await session.customRequest("threads", {});
        assert.equal(threads.threads[0].id, 1);
        const stack = await session.customRequest("stackTrace", { threadId: 1 });
        assert.equal(stack.stackFrames[0].name, "main");
        const stoppedCount = debugMessages.filter((message) => message.event === "stopped").length;
        await session.customRequest("stepIn", { threadId: 1 });
        await until(() => debugMessages.filter((message) => message.event === "stopped").length > stoppedCount, "real debugger should step into helper");
        const helperStack = await session.customRequest("stackTrace", { threadId: 1 });
        assert.equal(helperStack.stackFrames[0].name, "helper");
        const scopes = await session.customRequest("scopes", { frameId: helperStack.stackFrames[0].id });
        const variables = await session.customRequest("variables", { variablesReference: scopes.scopes[0].variablesReference });
        assert.equal(variables.variables[0].name, "param[0]");
        assert.equal(variables.variables[0].value, "4");
        await session.customRequest("continue", { threadId: 1 });
        await until(() => terminated, "real debug session should terminate");
        assert.ok(debugMessages.some((message) => message.event === "output" && message.body.output === "5\n"));
        const result = {
            status: "passed", vscode_version: vscode.version, extension: extension.id,
            qi_executable: vscode.workspace.getConfiguration("qi").get("executablePath"),
            checks: ["language-identification", "unsaved-frontend-diagnostics", "utf16-position", "completion", "hover", "definition", "dap-registration", "dap-launch-entry", "dap-step-in", "dap-parameter-value", "dap-output-termination"],
            duration_ms: Date.now() - started,
        };
        fs.writeFileSync(resultPath, JSON.stringify(result, null, 2));
        console.log(`QI_VSCODE_SMOKE ${JSON.stringify(result)}`);
    } catch (error) {
        fs.writeFileSync(resultPath, JSON.stringify({ status: "failed", message: error.message, stack: error.stack, duration_ms: Date.now() - started }, null, 2));
        throw error;
    } finally {
        if (session && !terminated) await vscode.debug.stopDebugging(session);
        for (const subscription of subscriptions) subscription.dispose();
    }
};
