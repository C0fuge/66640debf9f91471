// Validate original raw object members before JSON.parse can collapse duplicates.
// This also catches escaped aliases such as "con\u0074ext".
export function parseUniqueJson(raw:string):unknown {
 let i=0,depth=0;
 const space=()=>{while(/\s/u.test(raw[i]??"")&&i<raw.length)++i;};
 function string():string {const start=i++;while(i<raw.length){const c=raw[i++];if(c==='"')return JSON.parse(raw.slice(start,i)) as string;if(c==="\\")++i;}throw Error("Invalid JSON");}
 function value():void {
  space();if(++depth>128)throw Error("Invalid JSON");const c=raw[i];
  if(c==="{"){++i;space();const keys=new Set<string>();if(raw[i]!=="}")for(;;){space();if(raw[i]!=='"')throw Error("Invalid JSON");const key=string();if(keys.has(key))throw Error("Duplicate JSON member");keys.add(key);space();if(raw[i++]!==":")throw Error("Invalid JSON");value();space();if(raw[i]!==",")break;++i;}if(raw[i++]!=="}")throw Error("Invalid JSON");}
  else if(c==="["){++i;space();if(raw[i]!=="]")for(;;){value();space();if(raw[i]!==",")break;++i;}if(raw[i++]!=="]")throw Error("Invalid JSON");}
  else if(c==='"')string();else {const match=/^(?:true|false|null|-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?)/u.exec(raw.slice(i));if(!match)throw Error("Invalid JSON");i+=match[0].length;}
  --depth;
 }
 value();space();if(i!==raw.length)throw Error("Invalid JSON");return JSON.parse(raw);
}
