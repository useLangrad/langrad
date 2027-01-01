// What a call costs in dollars, from the price list of the gateway. Every
// figure here errs upward: a key is stopped a little early, never late.
const n = (v) => (Number.isFinite(Number(v)) ? Number(v) : 0);

/// Dollars for one token in and out of a text model, or nothing when the list names no price.
export const textPrice = (model) => {
  const p = model?.pricing ?? {}, top = (tiers, base) => Math.max(n(base), ...(Array.isArray(tiers) ? tiers.map((t) => n(t.cost)) : [0]));
  const input = top(p.input_tiers, p.input), output = top(p.output_tiers, p.output);
  return input > 0 && output > 0 ? { input, output } : undefined;
};

/// The most a text call can cost: no token is shorter than one byte of the request.
export const textWorst = (price, bytes, most) => bytes * price.input + most * price.output;
export const textReal = (price, usage) => n(usage?.prompt_tokens) * price.input + n(usage?.completion_tokens) * price.output;

/// Dollars for one picture: the dearest way the list names, or a fixed guess when it names none.
export const IMAGE_GUESS = 0.25;
export const imageCost = (model) => {
  const p = model?.pricing ?? {};
  const named = [n(p.image), ...(Array.isArray(p.image_dimension_quality_pricing) ? p.image_dimension_quality_pricing.map((t) => n(t.cost)) : [])];
  const most = Math.max(...named);
  return most > 0 ? most : IMAGE_GUESS;
};

/// Dollars for one video of `seconds`: the dearest price for a second, or a fixed guess for models priced by token.
export const VIDEO_GUESS = 0.5; // for each second
export const videoCost = (model, seconds) => {
  const list = model?.pricing?.video_duration_pricing;
  const second = Array.isArray(list) && list.length ? Math.max(...list.map((t) => n(t.cost_per_second))) : 0;
  return seconds * (second > 0 ? second : VIDEO_GUESS);
};

/// The shortest video a model makes, which is what a call gets when it names no length.
export const shortest = (model) => {
  const all = model?.video_capabilities?.supported_durations_seconds;
  return Array.isArray(all) && all.length ? Math.min(...all.map(Number).filter((s) => s > 0)) : 5;
};
