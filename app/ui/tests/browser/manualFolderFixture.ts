import type { CoreChange,CoreClient,CoreRequest,FolderManagementView,PluginSummary } from "../../src/core";

// Synthetic App proof boundary only. Native raw preservation/allocation is tested
// by the native fixture suite; these identities are deliberately reissued.
export function manualFolderFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,nextWrite:"normal"|"hold"|"unknown"|"refused"|"malformed"="normal",releaseWrite:(()=>void)|undefined;
  let originalApi:PluginSummary["negotiatedApi"],originalCaps:PluginSummary["capabilities"];
  const reads:CoreRequest[]=[],writes:CoreRequest[]=[],proofs=new Map<string,FolderManagementView>(),busy=new Set<string>();
  type Remote={title:string;deleted:boolean;added:string[];removed:string[]};const remote=new Map<string,Remote>();
  const ruleAdmission=(accountId:string)=>listeners.forEach(listener=>listener({kind:"folderRulesInvalidated",accountId}));
  function state(accountId:string){let value=remote.get(accountId);if(!value){value={title:"Literal <folder> & one",deleted:false,added:[],removed:[]};remote.set(accountId,value);}return value;}
  async function write(method:"createChatFolder"|"renameChatFolder"|"deleteChatFolder"|"setChatFolderChats",params:{accountId:string;context:string;folderId?:string;title?:string;chatChoiceIds?:string[];addChoiceIds?:string[];removeMemberIds?:string[]}){
    ruleAdmission(params.accountId);
    const proof=proofs.get(params.accountId);if(!enabled||busy.has(params.accountId)||!proof||proof.context!==params.context)throw {code:"conflict"};
    const folder=proof.manualFolders.find(folder=>folder.folderId===params.folderId);
    if(method!=="createChatFolder"&&!folder)throw {code:"conflict"};
    const choices=method==="createChatFolder"?params.chatChoiceIds??[]:params.addChoiceIds??[],removals=params.removeMemberIds??[];
    if(choices.some(id=>!proof.choices.some(choice=>choice.choiceId===id))||removals.some(id=>!folder?.members.some(member=>member.memberId===id&&!member.excluded)))throw {code:"conflict"};
    proofs.delete(params.accountId);busy.add(params.accountId);writes.push(structuredClone({method,params}) as CoreRequest);
    const mode=nextWrite;nextWrite="normal";
    try{if(mode==="hold")await new Promise<void>(resolve=>{releaseWrite=resolve;});if(mode==="refused")throw {code:"unsupported"};
      const current=state(params.accountId);
      if(method==="renameChatFolder")current.title=params.title!;if(method==="deleteChatFolder")current.deleted=true;
      if(method==="setChatFolderChats"){current.added.push(...choices.map(id=>proof.choices.find(choice=>choice.choiceId===id)!.title!));current.removed.push(...removals.map(id=>folder!.members.find(member=>member.memberId===id)!.title??"Unavailable chat"));}
      if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};if(mode==="malformed")return {} as unknown as null;return null;
    }finally{busy.delete(params.accountId);}
  }
  const methods:Pick<CoreClient,"readFolderManagement"|"createChatFolder"|"renameChatFolder"|"deleteChatFolder"|"setChatFolderChats">={
    readFolderManagement:async params=>{
      ruleAdmission(params.accountId);
      if(!enabled||busy.has(params.accountId))throw {code:"conflict"};proofs.delete(params.accountId);reads.push(structuredClone({method:"readFolderManagement",params}));
      const current=state(params.accountId),prefix="private-issued-"+(++serial),term=params.query.toLocaleLowerCase();
      const view:FolderManagementView={...params,context:prefix+"-proof",canCreate:true,manualFolders:current.deleted?[]:[{folderId:"explicit",title:current.title,canRename:true,canDelete:true,canSetChats:true,members:[
        {memberId:prefix+"-pin",title:"Pinned cached chat",pinned:true,excluded:false},
        {memberId:prefix+"-missing",title:null,pinned:false,excluded:false},
        {memberId:prefix+"-member",title:"Archived cached chat",pinned:false,excluded:false},
        {memberId:prefix+"-excluded",title:"Excluded reference",pinned:false,excluded:true},
        ...current.added.map((title,index)=>({memberId:prefix+"-added-"+index,title,pinned:false,excluded:false}))].filter(member=>!current.removed.includes(member.title??"Unavailable chat"))}],
        choices:[{choiceId:prefix+"-choice",title:"New saved choice",kind:"group"},{choiceId:prefix+"-other",title:"Other saved choice",kind:"private"}].filter(choice=>choice.title.toLocaleLowerCase().includes(term)),choicesTruncated:params.query===""};
      proofs.set(params.accountId,structuredClone(view));return view;
    },
    createChatFolder:params=>write("createChatFolder",params),renameChatFolder:params=>write("renameChatFolder",params),deleteChatFolder:params=>write("deleteChatFolder",params),setChatFolderChats:params=>write("setChatFolderChats",params),
  };
  return {methods,refresh(accountId:string){proofs.delete(accountId);return enabled?state(accountId):null;},
    controls:{
      manualFolders(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originalCaps=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:3};plugin.capabilities={...plugin.capabilities,folders:true,"folders.matching":true,"folders.manage":true,"folders.edit":true};}
        if(!value&&enabled){plugin.negotiatedApi=originalApi;plugin.capabilities=originalCaps;proofs.clear();remote.clear();}
        enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
      manualFolderReads:()=>reads,manualFolderWrites:()=>writes,
      nextManualFolderWrite(mode:typeof nextWrite){nextWrite=mode;},releaseManualFolderWrite(){releaseWrite?.();releaseWrite=undefined;},
      manualFolderVersion(minor:number|null){plugin.negotiatedApi=minor===null?null:{major:1,minor};listeners.forEach(listener=>listener({kind:"inventory"}));},
    }};
}
