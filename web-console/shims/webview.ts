/** `@tauri-apps/api/webview` for the web console: a browser gives no paths for dropped
 *  files, so they go to the upload window instead (src/web/UploadButton.tsx). */
interface DragDropEvent {
  payload:
    | { type: "enter" | "drop"; paths: string[]; position: { x: number; y: number } }
    | { type: "over"; position: { x: number; y: number } }
    | { type: "leave" };
}

export const getCurrentWebview = () => ({
  onDragDropEvent: async (_handler: (event: DragDropEvent) => void): Promise<() => void> => () => {},
});
