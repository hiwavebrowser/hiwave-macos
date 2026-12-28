for (let l of ['en-GB','fr','fr-FR','de','de-DE','ja','ja-JP']) {
    for (let type of ['conjunction','disjunction','unit']) {
        for (let style of ['long','short','narrow']) {
            let f = new Intl.ListFormat(l,{type,style});
            print(f.resolvedOptions().locale, f.format(['a','b']), f.format(['a','b','c']), f.formatToParts(['a','b','c']).map(x=>x.value).join(''));
        }
    }
}
for (let l of ['de','de-DE','ja','ja-JP']) {
    for (let type of ['cardinal','ordinal']) {
        let p = new Intl.PluralRules(l,{type});
        print(p.resolvedOptions().locale,p.resolvedOptions().pluralCategories.join(),[0,1,2,1.2].map(x=>p.select(x)).join(),[0,1,2].map(x=>p.selectRange(x,1)).join());
    }
}
for (let l of ['de','de-DE','ja','ja-JP','sv']) {
    let c = new Intl.Collator(l,{numeric:true});
    print(c.resolvedOptions().locale,['a10','a2','a1','z','ä','ö'].sort(c.compare).join(), 'ä'.localeCompare('z',l));
}
print('1'.localeCompare('2', 'de'));
