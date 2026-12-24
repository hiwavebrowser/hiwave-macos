function (setup) {
    var el = document.querySelector('.t') || document.body.firstElementChild;
    if (setup) new Function('el', setup)(el);
    var v = el.validity, flags = [];
    if (!v) return 'no validity';
    ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError', 'valid'].forEach(function (k) { if (v[k]) flags.push(k); });
    var heard = 0;
    el.addEventListener('invalid', function () { heard++; });
    var ok = el.checkValidity();
    return [flags.join('+'), el.willValidate ? 'candidate' : 'barred', ok, heard, el.validationMessage, el.matches(':valid'), el.matches(':invalid'), el.matches(':required')].join(' | ');
}
