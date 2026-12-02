import { isAbsolute } from "node:path";
import { workspace, window } from "vscode";
import { LanguageClient, type LanguageClientOptions } from "vscode-languageclient/node";

let client: LanguageClient | undefined;

export async function activate(): Promise<void> {
  const path = workspace.getConfiguration("hid.server").get<string>("path", "");
  if (path && !isAbsolute(path)) {
    void window.showErrorMessage("set `hid.server.path` to an absolute path or leave empty");
    return;
  }

  const command = path || "hid-lsp";
  const options: LanguageClientOptions = {
    documentSelector: [
      { scheme: "file", language: "hid" },
      { scheme: "file", language: "rust", pattern: "**/*.rs" },
    ],
  };

  // omit `--stdio` because `hid-lsp` uses stdio by default
  const server = new LanguageClient("hid", "HID", { command }, options);
  client = server;

  try {
    await server.start();
  } catch (error) {
    server.error(`could not start \`${command}\``, error);
  }
}

export async function deactivate(): Promise<void> {
  await client?.dispose();
  client = undefined;
}
