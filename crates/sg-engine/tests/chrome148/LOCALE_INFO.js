const proto = Intl.Locale.prototype;
for (const key of ['getCalendars','getCollations','getHourCycles','getNumberingSystems','getTimeZones','getTextInfo','getWeekInfo']) {
  const method = proto[key];
  const descriptor = Object.getOwnPropertyDescriptor(proto,key);
  print(method.name,method.length,descriptor.writable,descriptor.enumerable,descriptor.configurable,new Proxy(proto,{})[key] === method);
  try { method.call({}); } catch (e) { print(String(e)); }
  for (const tag of ['en','en-US','en-Latn','en-Latn-US']) {
    const loc = new Intl.Locale(tag);
    const value = loc[key]();
    if (value === undefined) print(tag,'undefined');
    else {
      if (value.weekend) value.weekend.pop();
      else if (Array.isArray(value)) value.pop();
      else value.direction = 'changed';
      print(tag,JSON.stringify(loc[key]()));
    }
  }
}
