// Clipboard with a visible fallback: if the browser refuses, the text opens in a dialog to copy by hand.
import { setState, toast } from './store.js';

export async function copyText(text, message = 'Copied') {
  try {
    if (!navigator.clipboard || !window.isSecureContext) throw new Error('clipboard unavailable');
    await navigator.clipboard.writeText(text);
    toast(message);
  } catch (_) {
    setState({ dialog: { kind: 'copy', text } });
  }
}
