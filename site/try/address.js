// What a typed text holds: an address, or what looks like a secret key. It is in
// a file of its own because the home page needs it too, without the rest.

/// The address in a text, or what looks like a secret key.
export const addressIn = (text) => {
  if (/(?<![0-9a-z])(0x)?[0-9a-f]{64}(?![0-9a-z])/i.test(text)) return { secret: true };
  const own = /(?<![0-9a-z])0x[0-9a-f]{40}(?![0-9a-z])/i.exec(text);
  if (own) return { address: own[0].toLowerCase() };
  const other = /(?<![0-9a-z])[1-9A-HJ-NP-Za-km-z]{32,44}(?![0-9a-z])/i.exec(text);
  if (other && /\d/.test(other[0]) && /[a-z]/.test(other[0]) && /[A-Z]/.test(other[0])) return { address: other[0], foreign: true };
};
