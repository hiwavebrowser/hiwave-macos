// Runs in the page (secure context). digest with its data given as undefined, beside digest with no data at all.
(async function () {
  var log = []; window.cryptoLog = log;
  async function t(name, f) { try { var v = await f(); log.push(name + ': ' + String(v)); } catch (e) { log.push(name + ': ' + e.name + ': ' + e.message); } }
  await t('digest, data undefined', function () { return crypto.subtle.digest('SHA-256', undefined); });
  await t('digest, no data', function () { return crypto.subtle.digest('SHA-256'); });
  window.cryptoDone = true;
})();
