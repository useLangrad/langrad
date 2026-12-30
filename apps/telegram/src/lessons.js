// Finds the saved answer that fits a question. Nothing is made up here: the
// words of the question are looked for in the saved questions, and that is all.
import { ASK_FITS } from "./settings.js";

const SMALL = new Set("a an and are be can did do does for how i in is it me my of on or our please that the there this to was we what when where which who why will you your".split(" "));

const words = (text) => {
  const all = [...new Set(String(text).normalize("NFKC").toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean))];
  const telling = all.filter((w) => !SMALL.has(w));
  return telling.length ? telling : all;
};

/// The lesson whose question shares most of its words with what was asked, or
/// nothing when none shares enough.
export const fit = (asked, lessons) => {
  const mine = new Set(words(asked));
  let best = null, most = 0;
  for (const lesson of lessons) {
    const theirs = words(lesson.question);
    if (!theirs.length) continue;
    const shared = theirs.filter((w) => mine.has(w)).length, part = shared / theirs.length;
    // Both ways: a long question must not fit a lesson by one common word.
    const score = part >= ASK_FITS ? part + shared / (mine.size + 1) : 0;
    if (score > most) { best = lesson; most = score; }
  }
  return best;
};
