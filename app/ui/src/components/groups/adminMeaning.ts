import type { AdminRights } from "../../core";
import type { MessageKey } from "../../i18n";
export const adminRightLabels={change_info:"Change group information",delete_messages:"Delete other people's messages",ban_users:"Ban or restrict members",invite_users:"Invite members",pin_messages:"Pin messages",add_admins:"Appoint administrators with equal or narrower privileges",manage_call:"Create and administer group video chats",manage_topics:"Create, delete and modify forum topics"} as const satisfies Record<keyof AdminRights,MessageKey>;
export const baseAdminMeaning="Base administrator access includes the admin log, member lists, statistics where available, seeing anonymous administrators and bypassing slow mode.";
export const demoteAdminMeaning="Demotion removes all administrator privileges. This person stays an ordinary member and is not banned or removed.";
export const adminOperationLabel=(operation:"promote"|"edit"|"demote")=>operation==="promote"?"Promote":operation==="edit"?"Change administrator privileges":"Demote";
