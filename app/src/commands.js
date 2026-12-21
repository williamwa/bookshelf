// Command registry (palette ">" commands + shortcuts). Owned by W4.
// commands: [{id, title, group, keys?, run(ctx), when?(state)}]
export const commands = []
/** Global key handler called by App before its built-in shortcuts. Return true if handled. */
export function handleKey(e) { return false }
