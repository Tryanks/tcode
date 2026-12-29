(function (event, run) {
  "use strict";
  const stringify = JSON.stringify;
  const failed = (error) => stringify({ error: String(error) });
  const answer = (value) => {
    try {
      return stringify({ value });
    } catch (error) {
      return failed(error);
    }
  };
  try {
    const result = run();
    if (!result || typeof result.then !== "function") return answer(result);
    let asked = false;
    let outcome = null;
    const tell = () => {
      if (asked && outcome !== null) window.dispatchEvent(new CustomEvent(event, { detail: outcome }));
    };
    const settle = (text) => {
      outcome = text;
      tell();
    };
    window.addEventListener(
      event + "?",
      () => {
        asked = true;
        tell();
      },
      { once: true }
    );
    result.then((value) => settle(answer(value)), (error) => settle(failed(error)));
    return stringify({ pending: true });
  } catch (error) {
    return failed(error);
  }
})
