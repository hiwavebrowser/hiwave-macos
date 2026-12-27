for (let [granularity, text] of [
    ['word','今日は天気です。Hello world'],
    ['word',"don't 42.0!"],
    ['grapheme','e\u0301🇩🇪👍🏽👩‍💻'],
    ['sentence','One. Two! What?'],
    ['word','']
]) {
    let s = new Intl.Segmenter('en-US', {granularity});
    let segments = s.segment(text);
    print(JSON.stringify(s.resolvedOptions()));
    print(JSON.stringify([...segments]));
    print(JSON.stringify([...segments].map(x => x.index)));
    for (let i of [-1, 0, 1, 3, text.length]) {
        let part = segments.containing(i);
        print(part ? JSON.stringify(part) : 'none');
    }
}
