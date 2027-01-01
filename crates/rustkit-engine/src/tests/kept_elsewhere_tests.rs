//! What a write changes of other elements: of an element that no selector and no parent ties to the written one (the
//! number of a list item, the image of a `<picture>`, an svg that uses a path elsewhere), and what comes down to children.
//! Each page is written to with kept boxes and with a whole build each time, and must look and read the same.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, splice_mismatches_for_test, splices_for_test, RetainedStyles};

/// Name, style sheet, body, a write, and a second one.
const PAGES: [[&str; 5]; 126] = [
    [r#"cellpadding"#, r#"td{}"#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"a.setAttribute('cellpadding',9)"#, r#"a.removeAttribute('cellpadding')"#],
    [r#"table border"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"a.setAttribute('border',3)"#, r#"a.removeAttribute('border')"#],
    [r#"table rules"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"a.setAttribute('rules','all')"#, r#"a.removeAttribute('rules')"#],
    [r#"cellspacing"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"a.setAttribute('cellspacing',9)"#, r#"a.removeAttribute('cellspacing')"#],
    [r#"width of a column"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"c.setAttribute('width',90)"#, r#"c.removeAttribute('width')"#],
    [r#"style of a column group"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"g.style.width='70px'"#, r#"g.style.width=''"#],
    [r#"background of a column"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"c.style.background='red'"#, r#"c.style.background=''"#],
    [r#"a column goes"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c width=90><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"window.C=c;c.remove()"#, r#"g.prepend(C)"#],
    [r#"colspan"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"d.colSpan=2"#, r#"d.colSpan=1"#],
    [r#"rowspan"#, r#""#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"d.rowSpan=2"#, r#"d.rowSpan=1"#],
    [r#"border of a collapsed cell"#, r#"table{border-collapse:collapse}td{border:1px solid}"#, r#"<table id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"d.style.borderRight='9px solid red'"#, r#"d.style.borderRight=''"#],
    [r#"align of a row"#, r#""#, r#"<table width=200 id=a cellpadding=2><colgroup id=g><col id=c><col></colgroup><tr id=r><td id=d>1<td>2<tr><td>3<td>4</table>"#, r#"r.setAttribute('align','right')"#, r#"r.removeAttribute('align')"#],
    [r#"row group align"#, r#""#, r#"<table width=200><tbody id=a><tr><td>1<td>2</table>"#, r#"a.setAttribute('align','right')"#, r#"a.removeAttribute('align')"#],
    [r#"value of an item"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"a.value=7"#, r#"a.removeAttribute('value')"#],
    [r#"start of a list"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"l.start=5"#, r#"l.removeAttribute('start')"#],
    [r#"a reversed list"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"l.reversed=true"#, r#"l.reversed=false"#],
    [r#"an item goes"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"window.A=a;a.remove()"#, r#"l.prepend(A)"#],
    [r#"an item is hidden"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"a.style.display='none'"#, r#"a.style.display=''"#],
    [r#"an item is no item"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"a.style.display='block'"#, r#"a.style.display=''"#],
    [r#"an item in front"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"var n=document.createElement('li');n.id='n';n.textContent='n';l.prepend(n)"#, r#"document.getElementById('n').remove()"#],
    [r#"type of a list"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"l.type='A'"#, r#"l.removeAttribute('type')"#],
    [r#"type of an item"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"a.type='A'"#, r#"a.removeAttribute('type')"#],
    [r#"style of a list"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"l.style.listStyleType='upper-roman'"#, r#"l.style.listStyleType=''"#],
    [r#"position of markers"#, r#""#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"l.style.listStyle='inside square'"#, r#"l.style.listStyle=''"#],
    [r#"colour of a marker"#, r#".on::marker{color:red;content:"x"}"#, r#"<ol id=l><li id=a>a<li id=b>b<li>c<ol><li>d</ol></ol><ul><li>e</ul>"#, r#"b.className='on'"#, r#"b.className=''"#],
    [r#"a counter goes up"#, r#".on{counter-increment:k 3}p::before{content:counter(k)}"#, r#"<i id=a>i</i><p>p</p><div><p>q</p></div>"#, r#"a.className='on'"#, r#"a.className=''"#],
    [r#"a counter starts again"#, r#".on{counter-reset:k 8}p::before{content:counter(k)}p{counter-increment:k}"#, r#"<p>o</p><i id=a>i</i><p>p</p><p>q</p>"#, r#"a.className='on'"#, r#"a.className=''"#],
    [r#"a counter of a hidden element"#, r#"p{counter-increment:k}p::before{content:counter(k)}"#, r#"<p id=a>o</p><p>p</p><p>q</p>"#, r#"a.style.display='none'"#, r#"a.style.display=''"#],
    [r#"a counter of a removed element"#, r#"p{counter-increment:k}p::before{content:counter(k)}"#, r#"<div id=r><p id=a>o</p></div><p>p</p><p>q</p>"#, r#"window.A=a;a.remove()"#, r#"r.append(A)"#],
    [r#"nested counters"#, r#"ul{counter-reset:k}li{counter-increment:k}li::before{content:counters(k,".")}"#, r#"<ul><li id=a>a<ul><li>b</ul><li>c<ul><li>d</ul></ul>"#, r#"a.style.counterIncrement='k 4'"#, r#"a.style.counterIncrement=''"#],
    [r#"a counter in ::after"#, r#".on::before{content:"";counter-increment:k 2}p::after{content:counter(k)}"#, r#"<i id=a>i</i><p>p</p>"#, r#"a.className='on'"#, r#"a.className=''"#],
    [r#"quotes"#, r#""#, r#"<q id=a>a<q>b</q></q><q>c</q>"#, r#"a.style.quotes='"<" ">" "[" "]"'"#, r#"a.style.quotes=''"#],
    [r#"an outer quote has no mark"#, r#".on::before{content:none}"#, r#"<q id=a>a<q>b</q></q><q>c</q>"#, r#"a.className='on'"#, r#"a.className=''"#],
    [r#"dir=auto and a text in it"#, r#""#, r#"<div id=d dir=auto><b id=a>abc</b> def</div><p>p</p>"#, r#"a.textContent='אבג'"#, r#"a.textContent='abc'"#],
    [r#"dir=auto and a text node"#, r#""#, r#"<div id=d dir=auto><b id=a>abc</b> def</div><p>p</p>"#, r#"a.firstChild.data='אבג'"#, r#"a.firstChild.data='abc'"#],
    [r#"dir=auto of an input"#, r#""#, r#"<input id=a dir=auto value=abc>"#, r#"a.value='אבג'"#, r#"a.value='abc'"#],
    [r#"dir of a parent"#, r#":dir(rtl){color:red}"#, r#"<div id=a><p>p<b>b</b></p></div>"#, r#"a.dir='rtl'"#, r#"a.dir=''"#],
    [r#"bdi"#, r#""#, r#"<p>x <bdi id=a>abc</bdi> y</p>"#, r#"a.textContent='אבג'"#, r#"a.textContent='abc'"#],
    [r#"lang of a parent"#, r#":lang(de) b{color:red}b:lang(fr){color:blue}q:lang(de){color:green}"#, r#"<div id=a><p>p<b>b</b><q>q</q></p></div>"#, r#"a.lang='de'"#, r#"a.lang='fr'"#],
    [r#"details"#, r#""#, r#"<details id=a><summary id=s>s</summary><p>p</p></details><p>n</p>"#, r#"a.open=true"#, r#"a.open=false"#],
    [r#"a second summary"#, r#""#, r#"<details id=a open><summary id=s>s</summary><summary id=t>t</summary></details>"#, r#"window.A=s;s.remove()"#, r#"a.prepend(A)"#],
    [r#"fieldset disabled"#, r#":disabled{color:red;width:33px}:enabled{color:green}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"s.disabled=true"#, r#"s.disabled=false"#],
    [r#"the first legend of a disabled fieldset"#, r#":disabled{color:red;width:33px}"#, r#"<form id=f><fieldset disabled id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"window.A=g;g.remove();s.append(A)"#, r#"s.prepend(A)"#],
    [r#"fieldset:invalid"#, r#"fieldset:invalid{border:9px solid red}form:invalid{color:blue}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"a.required=true"#, r#"a.required=false"#],
    [r#"form:invalid and a value"#, r#"fieldset:invalid{border:9px solid red}form:invalid{color:blue}form:valid{padding:3px}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a required name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"a.value='x'"#, r#"a.value=''"#],
    [r#"form:invalid and a control elsewhere"#, r#"form:invalid{color:blue;padding:3px}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"e.required=true"#, r#"e.removeAttribute('form')"#],
    [r#"setCustomValidity"#, r#"input:invalid{width:33px}form:invalid{padding:3px}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"a.setCustomValidity('x')"#, r#"a.setCustomValidity('')"#],
    [r#"minlength and pattern"#, r#"input:invalid{width:33px}input:valid{width:44px}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a value=abc name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"a.pattern='x'"#, r#"a.removeAttribute('pattern')"#],
    [r#"in range"#, r#":in-range{width:33px}:out-of-range{width:44px}"#, r#"<input id=a type=number min=1 max=5 value=3>"#, r#"a.max=2"#, r#"a.max=9"#],
    [r#"the default button"#, r#":default{width:77px}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"b.type='button'"#, r#"b.type='submit'"#],
    [r#"a button before the default one"#, r#":default{width:77px}"#, r#"<form id=f><fieldset id=s><legend id=g>g<input id=i></legend><input id=a name=n><button id=b>b</button></fieldset></form><input id=e form=f>"#, r#"var n=document.createElement('button');n.id='n';s.prepend(n)"#, r#"document.getElementById('n').remove()"#],
    [r#"placeholder shown"#, r#":placeholder-shown{width:33px}"#, r#"<input id=a placeholder=x>"#, r#"a.value='v'"#, r#"a.value=''"#],
    [r#"placeholder text"#, r#""#, r#"<input id=a placeholder=x>"#, r#"a.placeholder='other'"#, r#"a.placeholder=''"#],
    [r#"type of an input"#, r#""#, r#"<input id=a value=v><p>p</p>"#, r#"a.type='checkbox'"#, r#"a.type='text'"#],
    [r#"a radio button of the group"#, r#":checked{width:33px}:checked+p{color:red}"#, r#"<input id=a type=radio name=n checked><p>p</p><input id=b type=radio name=n><p>q</p>"#, r#"b.checked=true"#, r#"a.checked=true"#],
    [r#"a radio button changes group"#, r#":checked{width:33px}:indeterminate{width:44px}"#, r#"<input id=a type=radio name=n checked><input id=b type=radio name=n><input id=c type=radio name=m>"#, r#"b.name='m'"#, r#"c.checked=true"#],
    [r#"a radio button of a list with checkboxes"#, r#":is([type=radio],[type=checkbox]):indeterminate{width:44px}"#, r#"<input id=a type=radio name=n><input id=b type=radio name=n>"#, r#"a.checked=true"#, r#"a.checked=false"#],
    [r#"a radio button that is no checkbox"#, r#"input:not([type=checkbox]):indeterminate{width:44px}"#, r#"<input id=a type=radio name=n><input id=b type=radio name=n>"#, r#"a.checked=true"#, r#"a.checked=false"#],
    [r#"a radio button of the class checkbox"#, r#".checkbox:indeterminate{width:44px}"#, r#"<input id=a type=radio name=n><input id=b class=checkbox type=radio name=n>"#, r#"a.checked=true"#, r#"a.checked=false"#],
    [r#"a default button with checkbox in its id"#, r#"#checkbox-group:default{width:77px}"#, r#"<form id=f><p id=q>q</p><button id=checkbox-group>b</button></form>"#, r#"var n=document.createElement('button');n.id='n';q.append(n)"#, r#"document.getElementById('n').remove()"#],
    [r#"a form gets the id a button names"#, r#":default{width:77px}"#, r#"<form id=g></form><button id=b form=f>b</button>"#, r#"g.id='f'"#, r#"document.getElementById('f').id='g'"#],
    [r#"a form gets the id a radio button names"#, r#":indeterminate{width:44px}"#, r#"<form id=g></form><input id=a type=radio name=n form=f checked><input id=b type=radio name=n>"#, r#"g.id='f'"#, r#"document.getElementById('f').id='g'"#],
    [r#"a form comes and goes"#, r#":default{width:77px}:indeterminate{width:44px}"#, r#"<p id=q>q</p><button id=c form=f>b</button><input id=a type=radio name=n form=f checked><input id=b type=radio name=n>"#, r#"var n=document.createElement('form');n.id='f';q.append(n)"#, r#"document.getElementById('f').remove()"#],
    [r#"another element takes the id of a form"#, r#":default{width:77px}"#, r#"<p id=q>q</p><form id=f></form><button id=b form=f>b</button>"#, r#"q.id='f'"#, r#"document.querySelector('p[id=f]').id='q'"#],
    [r#"a checkbox by its label"#, r#":checked+p{color:red}"#, r#"<label id=l for=a>l</label><input id=a type=checkbox><p>p</p>"#, r#"l.click()"#, r#"l.click()"#],
    [r#"an option"#, r#""#, r#"<select id=s><optgroup id=g label=g><option id=a>a<option id=b>b</optgroup></select><select id=m multiple><option>x<option id=c>y</select>"#, r#"a.textContent='a long one'"#, r#"b.selected=true"#],
    [r#"options come and go"#, r#""#, r#"<select id=s><option id=a>a<option id=b>b</select><p>p</p>"#, r#"var n=document.createElement('option');n.id='n';n.textContent='a much longer one';s.append(n)"#, r#"document.getElementById('n').remove()"#],
    [r#"label of a group"#, r#""#, r#"<select id=s size=4><optgroup id=g label=g><option id=a>a<option id=b>b</optgroup></select>"#, r#"g.label='other'"#, r#"g.disabled=true"#],
    [r#"size of a select"#, r#""#, r#"<select id=s><option id=a>a<option id=b>b</select><p>p</p>"#, r#"s.size=3"#, r#"s.multiple=true"#],
    [r#"style of an option"#, r#""#, r#"<select id=s size=3><option id=a>a<option id=b>b</select><p>p</p>"#, r#"b.style.color='red'"#, r#"b.style.display='none'"#],
    [r#"textarea"#, r#""#, r#"<textarea id=a>t</textarea>"#, r#"a.value='other'"#, r#"a.textContent='third';a.rows=5"#],
    [r#"progress and meter"#, r#""#, r#"<progress id=a max=10 value=2></progress><meter id=b value=.2></meter>"#, r#"a.value=7;b.value=.9"#, r#"a.removeAttribute('value')"#],
    [r#"a range"#, r#""#, r#"<input id=a type=range min=0 max=10 value=2>"#, r#"a.value=9"#, r#"a.max=100"#],
    [r#"use of a path elsewhere"#, r#""#, r#"<svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div>"#, r#"s.setAttribute('d','M0 0h30v30z')"#, r#"s.setAttribute('d','M0 0h9v9z')"#],
    [r#"class of a path elsewhere"#, r#".on{stroke:blue;fill:lime}"#, r#"<svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div>"#, r#"s.setAttribute('class','on')"#, r#"s.setAttribute('class','')"#],
    [r#"a gradient elsewhere"#, r#""#, r#"<svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div>"#, r#"t.setAttribute('stop-color','blue')"#, r#"t.style.stopColor='green'"#],
    [r#"a symbol elsewhere"#, r#""#, r#"<svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div>"#, r#"q.setAttribute('r',15)"#, r#"q.remove()"#],
    [r#"a clip path elsewhere"#, r#""#, r#"<svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div>"#, r#"x.setAttribute('width',9)"#, r#"x.remove()"#],
    [r#"the id a use names"#, r#""#, r#"<svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div>"#, r#"s.id='z'"#, r#"document.getElementById('z').id='s'"#],
    [r#"colour of a parent of svg"#, r#"path{fill:currentColor}"#, r#"<div id=a><svg width=40 height=40><defs><path id=s class=k d='M0 0h9v9z'/><linearGradient id=g><stop id=t stop-color=red /></linearGradient><symbol id=y><circle id=q r=5 /></symbol><clipPath id=c><rect id=x width=5 height=5 /></clipPath></defs></svg><p>p</p><svg id=u width=40 height=40><use href=#s fill=url(#g) /><use href=#y /></svg><div style='clip-path:url(#c);background:red'>d</div></div>"#, r#"a.style.color='red'"#, r#"a.style.color=''"#],
    [r#"first letter"#, r#"p::first-letter{font-size:30px;color:red}"#, r#"<p id=p><b id=a>abc</b> def</p>"#, r#"a.textContent='xyz'"#, r#"a.textContent=''"#],
    [r#"first line"#, r#"p::first-line{color:red;font-size:20px}"#, r#"<p id=p><b id=a>abc</b> def<br>x</p>"#, r#"a.textContent='xyz'"#, r#"a.innerHTML='<br>'"#],
    [r#"a source of a picture"#, r#""#, r#"<picture id=p><source id=s width=30 height=30 srcset=x.png><img id=a src=y.png></picture>"#, r#"s.setAttribute('width',90)"#, r#"s.media='(max-width:1px)'"#],
    [r#"a source comes and goes"#, r#""#, r#"<picture id=p><img id=a src=y.png></picture>"#, r#"var n=document.createElement('source');n.id='n';n.width=70;n.height=20;n.srcset='x.png';p.prepend(n)"#, r#"document.getElementById('n').remove()"#],
    [r#"an image"#, r#""#, r#"<p>x<img id=a alt=alt width=20>y</p>"#, r#"a.width=50;a.height=9"#, r#"a.alt='other';a.removeAttribute('width')"#],
    [r#"a canvas"#, r#""#, r#"<p>x<canvas id=a width=20 height=20></canvas>y</p>"#, r#"a.width=50"#, r#"a.height=5"#],
    [r#"a slot name"#, r#":is(b){}"#, r#"<div id=h><b id=a slot=x>a</b><i id=b>b</i></div><script>var root=h.attachShadow({mode:'open'});root.innerHTML='<style>:host(.on){color:red}::slotted(b){color:blue}::slotted(.w){width:50px;display:block}.p{color:green}</style><p id=p><slot id=s name=x>none</slot></p><div part=q id=d><slot id=t>none</slot></div>'</script>"#, r#"a.slot='y'"#, r#"a.slot='x'"#],
    [r#"the name of a slot"#, r#""#, r#"<div id=h><b id=a slot=x>a</b><i id=b>b</i></div><script>var root=h.attachShadow({mode:'open'});root.innerHTML='<style>:host(.on){color:red}::slotted(b){color:blue}::slotted(.w){width:50px;display:block}.p{color:green}</style><p id=p><slot id=s name=x>none</slot></p><div part=q id=d><slot id=t>none</slot></div>'</script>"#, r#"root.getElementById('s').name='y'"#, r#"root.getElementById('s').name='x'"#],
    [r#"a class a shadow sheet reads"#, r#""#, r#"<div id=h><b id=a slot=x>a</b><i id=b>b</i></div><script>var root=h.attachShadow({mode:'open'});root.innerHTML='<style>:host(.on){color:red}::slotted(b){color:blue}::slotted(.w){width:50px;display:block}.p{color:green}</style><p id=p><slot id=s name=x>none</slot></p><div part=q id=d><slot id=t>none</slot></div>'</script>"#, r#"h.className='on';a.className='w'"#, r#"h.className='';a.className=''"#],
    [r#"a part"#, r#"#h::part(q){color:red;border:1px solid}#h::part(z){padding:4px}"#, r#"<div id=h><b id=a slot=x>a</b><i id=b>b</i></div><script>var root=h.attachShadow({mode:'open'});root.innerHTML='<style>:host(.on){color:red}::slotted(b){color:blue}::slotted(.w){width:50px;display:block}.p{color:green}</style><p id=p><slot id=s name=x>none</slot></p><div part=q id=d><slot id=t>none</slot></div>'</script>"#, r#"root.getElementById('d').setAttribute('part','z')"#, r#"root.getElementById('d').removeAttribute('part')"#],
    [r#"a shadow tree attached late"#, r#""#, r#"<div id=h>text<b>b</b></div><p>p</p>"#, r#"h.attachShadow({mode:'open'}).innerHTML='<i>s</i><slot></slot>'"#, r#"h.shadowRoot.innerHTML='<u>t</u>'"#],
    [r#"slotted content goes"#, r#""#, r#"<div id=h><b id=a slot=x>a</b><i id=b>b</i></div><script>var root=h.attachShadow({mode:'open'});root.innerHTML='<style>:host(.on){color:red}::slotted(b){color:blue}::slotted(.w){width:50px;display:block}.p{color:green}</style><p id=p><slot id=s name=x>none</slot></p><div part=q id=d><slot id=t>none</slot></div>'</script>"#, r#"window.A=a;a.remove()"#, r#"h.append(A)"#],
    [r#"a dialog"#, r#"dialog:modal{color:red}dialog::backdrop{background:blue}"#, r#"<dialog id=a>d<p>p</p></dialog><p>q</p>"#, r#"a.showModal()"#, r#"a.close()"#],
    [r#"a dialog by attribute"#, r#""#, r#"<dialog id=a>d<p>p</p></dialog><p>q</p>"#, r#"a.show()"#, r#"a.removeAttribute('open')"#],
    [r#"a popover"#, r#":popover-open{color:red}"#, r#"<div id=a popover>d<p>p</p></div><p>q</p>"#, r#"a.showPopover()"#, r#"a.hidePopover()"#],
    [r#"hidden"#, r#""#, r#"<div id=a>d<p>p</p></div><p>q</p>"#, r#"a.hidden=true"#, r#"a.hidden=false"#],
    [r#"inherit of a property that does not"#, r#"b{border:inherit;width:inherit;display:block}"#, r#"<div id=a style='border:1px solid'><b>b</b></div>"#, r#"a.style.border='5px solid red'"#, r#"a.style.width='90px'"#],
    [r#"a custom property"#, r#"b{color:var(--c);width:calc(var(--w)*2);display:block}"#, r#"<div id=a><p><b>b</b></p></div>"#, r#"a.style.setProperty('--c','red')"#, r#"a.style.setProperty('--w','40px')"#],
    [r#"font size above"#, r#"b{padding:1em;line-height:2}u{width:2ch}"#, r#"<div id=a><p><b>b</b><u>u</u></p></div>"#, r#"a.style.fontSize='30px'"#, r#"a.style.lineHeight='50px'"#],
    [r#"zoom above"#, r#"b{width:20px;display:block}"#, r#"<div id=a><p><b>b</b></p></div>"#, r#"a.style.zoom=2"#, r#"a.style.zoom=''"#],
    [r#"a parent turns flex"#, r#"b{color:red}"#, r#"<div id=a>x<b>b</b><i>i</i></div>"#, r#"a.style.display='flex'"#, r#"a.style.display='inline'"#],
    [r#"a parent turns contents"#, r#""#, r#"<div id=a>x<b>b</b><p>i</p></div><p>p</p>"#, r#"a.style.display='contents'"#, r#"a.style.display=''"#],
    [r#"a child turns block"#, r#""#, r#"<div>x<b id=a>b</b>y<i>i</i></div>"#, r#"a.style.display='block'"#, r#"a.style.display=''"#],
    [r#"a child turns cell"#, r#""#, r#"<div>x<b id=a style='display:table-cell'>b</b><i style='display:table-cell'>i</i></div>"#, r#"a.style.display='block'"#, r#"a.style.display='table-row'"#],
    [r#"white space beside"#, r#""#, r#"<div>x <b id=a>b</b> <i>i</i> y</div>"#, r#"a.textContent='b '"#, r#"a.style.display='none'"#],
    [r#"white space kept"#, r#""#, r#"<div id=a>x  <b>b  c</b>  <i>i</i> y</div>"#, r#"a.style.whiteSpace='pre'"#, r#"a.style.whiteSpace=''"#],
    [r#"a line through"#, r#""#, r#"<div id=a>x<b>b<i>i</i></b></div>"#, r#"a.style.textDecoration='underline red'"#, r#"a.style.textDecoration=''"#],
    [r#"a containing block"#, r#"b{position:absolute;right:0;bottom:0}"#, r#"<div id=a style='width:90px;height:50px'><p><b>b</b></p></div>"#, r#"a.style.position='relative'"#, r#"a.style.position=''"#],
    [r#"fixed in a transform"#, r#"b{position:fixed;left:5px;top:5px}"#, r#"<div id=a style='margin:40px'><p><b>b</b></p></div>"#, r#"a.style.transform='translateX(9px)'"#, r#"a.style.transform=''"#],
    [r#"a float beside"#, r#""#, r#"<div><b id=a>b</b><p>long text beside</p></div><p>n</p>"#, r#"a.style.float='left'"#, r#"a.style.float=''"#],
    [r#"margins that meet"#, r#""#, r#"<div id=a><p>p</p></div><p>n</p>"#, r#"a.style.padding='1px'"#, r#"a.style.padding=''"#],
    [r#"a style query"#, r#"@container style(--t:1){b{color:red}}@container n (min-width:10px){i{color:blue}}"#, r#"<div id=a><b>b</b><i>i</i></div>"#, r#"a.style.setProperty('--t','1')"#, r#"a.style.container='n / inline-size'"#],
    [r#"a float that no longer comes out"#, r#".f{float:left;width:50px;height:30px}.c{container-type:inline-size}@container (min-width:10px){b{color:red}}"#, r#"<div id=a><i class=f>f</i></div><div class=c><b>b</b></div>"#, r#"a.style.display='flow-root'"#, r#"a.style.display=''"#],
    [r#"a float before a container"#, r#".f{float:left;width:50px;height:30px}.c{container-type:inline-size}@container (min-width:10px){b{color:red}}"#, r#"<div><i class=f id=a>f</i><div class=c><b>b</b></div></div><div class=c><b>b</b></div>"#, r#"a.style.cssFloat='none'"#, r#"a.style.cssFloat='left'"#],
    [r#"a container shut off from a float"#, r#".f{float:left;width:50px;height:30px}.c{container-type:inline-size}@container (min-width:10px){b{color:red}}"#, r#"<i class=f>f</i><div id=a><div><div class=c><b>b</b></div></div></div>"#, r#"a.style.clear='both'"#, r#"a.style.display='flow-root'"#],
    [r#"a scrolled element"#, r#"#a{height:20px;overflow:auto}"#, r#"<div id=a><p>p</p><p id=b>q</p><p>r</p></div>"#, r#"a.scrollTop=15"#, r#"b.style.height='90px'"#],
    [r#"focus"#, r#"input:focus{width:33px}div:focus-within{color:red}"#, r#"<div><input id=a></div><p>p</p>"#, r#"a.focus()"#, r#"a.blur()"#],
    [r#"the target of a hash"#, r#":target{color:red;width:33px;display:block}"#, r#"<b id=a>a</b><b id=b>b</b>"#, r#"location.hash='a'"#, r#"location.hash='b'"#],
    [r#"a link"#, r#"a:link{color:red}a:any-link{padding:3px}"#, r#"<a id=a>a<b>b</b></a>"#, r#"a.href='x'"#, r#"a.removeAttribute('href')"#],
    [r#"read-write"#, r#":read-write{color:red}"#, r#"<div id=a>a<p>p<b>b</b></p></div>"#, r#"a.contentEditable='true'"#, r#"a.contentEditable='false'"#],
    [r#"an adopted sheet"#, r#""#, r#"<p id=a>p</p>"#, r#"var w=new CSSStyleSheet();w.replaceSync('p{color:red;width:50px}');document.adoptedStyleSheets=[w]"#, r#"document.adoptedStyleSheets=[]"#],
    [r#"a rule in a sheet"#, r#""#, r#"<style id=s>u{}</style><p id=a>p</p>"#, r#"s.sheet.insertRule('p{color:red;width:50px}')"#, r#"s.sheet.deleteRule(0)"#],
    [r#"a registered property"#, r#"b{width:var(--r);display:block}"#, r#"<div id=a style='--r:30px'><b>b</b></div>"#, r#"CSS.registerProperty({name:'--r',syntax:'<length>',inherits:false,initialValue:'70px'})"#, r#"a.style.setProperty('--r','9px')"#],
    [r#"hr and font"#, r#""#, r#"<hr id=a><font id=b>f<b>b</b></font><br id=c clear=all>"#, r#"a.size=9;b.size=7"#, r#"a.width=50;b.color='red'"#],
    [r#"the body of the page"#, r#""#, r#"<p id=a>p</p>"#, r#"document.body.style.background='red'"#, r#"document.body.style.overflow='hidden'"#],
    [r#"an animated ancestor"#, r#"@keyframes k{from{color:red}to{color:red}}"#, r#"<div id=a>a<p>p<b>b</b></p></div>"#, r#"a.style.animation='k 100s'"#, r#"a.style.animation=''"#],
];

/// Where every element stands and what its styles are, shadow trees and pseudo-elements included.
const LOOK: &str = "window.look = function () { var out = []; (function walk(n) { [].forEach.call(n.children, function (e) { \
    var r = e.getBoundingClientRect(), t = [e.localName + '#' + e.id, r.x, r.y, r.width, r.height]; \
    [null, '::before', '::after', '::marker', '::first-letter'].forEach(function (p) { var s = getComputedStyle(e, p); \
        t.push([s.display, s.color, s.width, s.fontSize, s.content, s.direction, s.paddingLeft, s.borderTopWidth, s.textAlign, s.listStyleType, s.fill].join()); }); \
    out.push(t.join(' ')); if (e.shadowRoot) walk(e.shadowRoot); walk(e); }); })(document); return out.join('\\n'); };";

/// What the page shows after each step: read in the task of the write, and painted.
fn shows(page: &[&str; 5], mode: RetainedStyles) -> Vec<String> {
    let [_, css, body, first, second] = page;
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 500 }).expect("view");
    let html = format!(
        "<!doctype html><style>body{{margin:0;font:10px/12px monospace}}{css}</style><body><p id=o>o</p>{body}<p id=z>z</p><script>{LOOK}</script>"
    );
    engine.load_html(view, &html).expect("load");
    let mut shown = Vec::new();
    let mut step = |script: &str, read: bool| {
        let read = if read { "look()" } else { "''" };
        let got = engine.execute_script(view, &format!("(function () {{ var e = ''; try {{ {script} }} catch (x) {{ e = x.name; }} return e + {read}; }})()"));
        let list = engine.views[&view].display_list.as_ref().map(|list| format!("{:?}", list.commands));
        shown.push(format!("{got:?}\n{list:?}"));
    };
    step("o.style.width = '90px'", true);
    for (write, elsewhere) in [(first, "o.style.width = '80px'"), (second, "z.style.width = '80px'")] {
        step(write, true);
        step(elsewhere, true);
    }
    for (write, elsewhere) in [(first, "o.style.width = '70px'"), (second, "z.style.width = '70px'")] {
        step(write, false);
        step(elsewhere, false);
        step("", true);
    }
    set_retained_styles_for_test(None);
    shown
}

/// The pages whose number leaves `part` when divided by four.
fn same_as_whole_builds(part: usize) {
    let (mut wrong, mut idle) = (Vec::new(), Vec::new());
    let spliced = splices_for_test().0;
    for page in PAGES.iter().skip(part).step_by(4) {
        let whole = shows(page, RetainedStyles::Off);
        if whole[1] == whole[0] {
            idle.push(page[0]);
        }
        for mode in [RetainedStyles::Boxes, RetainedStyles::BoxesVerify] {
            let before = splice_mismatches_for_test();
            let kept = shows(page, mode);
            let found = splice_mismatches_for_test() - before;
            if let Some(at) = (0..whole.len()).find(|at| whole[*at] != kept[*at]) {
                let (a, b) = (&whole[at], &kept[at]);
                let from = a.char_indices().zip(b.chars()).find(|((_, x), y)| x != y).map_or(0, |((i, _), _)| i);
                let part = |s: &str| s.chars().skip(a[..from].chars().count().saturating_sub(90)).take(160).collect::<String>();
                wrong.push(format!("{}, {mode:?}, step {at}:\n   whole {}\n   kept  {}", page[0], part(a), part(b)));
            }
            if found > 0 {
                wrong.push(format!("{}, {mode:?}: {found} spliced builds differ", page[0]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}\n(no change seen: {idle:?})", wrong.len(), wrong.join("\n"));
    assert!(idle.len() < 12, "the first write changes nothing: {idle:?}");
    assert!(splices_for_test().0 - spliced > 60, "{:?}", splices_for_test());
}

#[test]
fn writes_that_change_other_elements_first_part() {
    same_as_whole_builds(0);
}

#[test]
fn writes_that_change_other_elements_second_part() {
    same_as_whole_builds(1);
}

#[test]
fn writes_that_change_other_elements_third_part() {
    same_as_whole_builds(2);
}

#[test]
fn writes_that_change_other_elements_fourth_part() {
    same_as_whole_builds(3);
}

/// Only a test of the compound itself says that it matches nothing but checkboxes or progress bars.
#[test]
fn which_selectors_answer_for_themselves() {
    let itself = crate::form_groups::answers_for_itself;
    for compound in [
        "[type=checkbox]:indeterminate",
        "input.a[ type = 'Checkbox' ]:default",
        ".form-check[type=\"checkbox\" i]:is(.a, .b):indeterminate",
        "progress:indeterminate",
        "PROGRESS.a:indeterminate",
    ] {
        assert!(itself(compound), "{compound}");
    }
    for compound in [
        ":indeterminate",
        ":is([type=radio],[type=checkbox]):indeterminate",
        "input:not([type=checkbox]):indeterminate",
        ".checkbox:indeterminate",
        "#checkbox-group:default",
        ".a\\[type=checkbox\\]:indeterminate",
        "[data-type=checkbox]:indeterminate",
        "[type^=checkbox]:indeterminate",
        "[title='[type=checkbox]']:indeterminate",
        "progress-x:indeterminate",
        ":not(progress):indeterminate",
        "[type=checkbox] & input:indeterminate",
        "progress + :indeterminate",
    ] {
        assert!(!itself(compound), "{compound}");
    }
}
