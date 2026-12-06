// Unrelated browser fixtures never advertise or execute reviewed sign-out.
export const noAccountSignOut={
 reviewAccountSignOut:async()=>{throw Error("Unexpected sign-out read");},
 discardAccountSignOut:async()=>{throw Error("Unexpected sign-out cleanup");},
 signOutAccount:async()=>{throw Error("Unexpected sign-out final");},
 accountSignOutStatus:async()=>{throw Error("Unexpected sign-out lookup");},
};
