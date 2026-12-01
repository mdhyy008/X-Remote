/** PIN 仅做本地混淆存储，避免设置文件里出现明文。 */
export function hashPin(pin: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < pin.length; i++) {
    const c = pin.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193) >>> 0;
    h2 = Math.imul(h2 + c, 2654435761) >>> 0;
    h2 ^= h2 >>> 13;
  }
  return (
    h1.toString(16).padStart(8, "0") + h2.toString(16).padStart(8, "0")
  );
}
