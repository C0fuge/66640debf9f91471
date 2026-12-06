// Other browser fixtures never advertise reviewed Telegram folder rules.
export const noFolderRules={
 reviewFolderRules:async()=>{throw Error("Unexpected folder rules read");},
 discardFolderRules:async()=>{throw Error("Unexpected folder rules cleanup");},
 setChatFolderRules:async()=>{throw Error("Unexpected folder rules final");},
 folderRulesStatus:async()=>{throw Error("Unexpected folder rules lookup");},
};
