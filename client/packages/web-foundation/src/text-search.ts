const PLAIN_LETTERS: Record<string, string> = {
  // Apostrophes are left out.
  "'": "", "’": "", "‘": "", "`": "", "ʼ": "",
  // Letters that Unicode does not see as a plain letter with an accent.
  ø: "o", ł: "l", đ: "d", ð: "d", ħ: "h", ı: "i", æ: "ae", œ: "oe", ß: "ss", þ: "th",
};

/**
 * `value` in small letters without accents or apostrophes, so that typing "amelie" finds
 * "Amélie" and "oceans" finds "Ocean’s". Fold both the typed text and the name.
 *
 * Keep it the same as the server's `text_search.rs`. Only Latin, Greek and Cyrillic accents
 * go: marks of other scripts change the word, such as Japanese voicing marks.
 */
export function foldText(value: string): string {
  const letters = value.normalize("NFKD").replace(/[\u0300-\u036f]/g, "").normalize("NFC");
  // One letter at a time, so that a Greek sigma is the same at the end of a word.
  return Array.from(letters, letter => letter.toLowerCase()).map(letter => PLAIN_LETTERS[letter] ?? letter).join("");
}
