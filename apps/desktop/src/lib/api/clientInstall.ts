import { invoke } from '@tauri-apps/api/core';

/** Add Beacon Gateway to VS Code via deep link. */
export async function addToVscode(gatewayUrl: string): Promise<void> {
  return invoke('add_to_vscode', { gatewayUrl });
}

/** Add Beacon Gateway to Cursor via deep link. */
export async function addToCursor(gatewayUrl: string): Promise<void> {
  return invoke('add_to_cursor', { gatewayUrl });
}
