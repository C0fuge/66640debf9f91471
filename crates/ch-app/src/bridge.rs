use crate::{
    App, events, pinned::account_controls::Intent as AccountControl,
    projection::{self, blocking},
    wire::{Failure, Request, Result, Thread, Window},
};
use ch_core::{
    outbox::OutboxKind,
    runtime::NewAccount,
};
use ch_db::types::{AccountRow, ConversationRow};
use ch_protocol::{
    Empty,
    common::is_valid_id,
    dto::Entity,
    methods::{AuthBeginParams, AuthCancelParams, AuthSubmitParams},
};
use serde_json::{Value, json};

impl App {
    pub(crate) async fn account(&self, id: &str) -> Result<AccountRow> {
        if !is_valid_id(id) {
            return Err(Failure::Invalid);
        }
        self.core.accounts().get(id).await?.ok_or(Failure::Missing)
    }

    pub(crate) async fn thread(&self, key: &Thread) -> Result<(ConversationRow, bool)> {
        if !is_valid_id(&key.account_id)
            || !is_valid_id(&key.chat_id)
            || key.topic_id.as_deref().is_some_and(|id| !is_valid_id(id))
        {
            return Err(Failure::Invalid);
        }
        let key = key.clone();
        self.read(move |db| {
            let c = ch_db::get_conversation(db.conn(), &key.account_id, &key.chat_id)?
                .filter(|c| !c.is_gone)
                .ok_or(Failure::Missing)?;
            let closed = match key.topic_id {
                Some(topic) => {
                    ch_db::get_topic(db.conn(), c.id, &topic)?
                        .filter(|t| !t.is_gone)
                        .ok_or(Failure::Missing)?
                        .closed
                }
                None => false,
            };
            Ok((c, closed))
        })
        .await
    }

    pub(crate) async fn dispatch(&self, request: Request, caller:tokio_util::sync::CancellationToken,admission:&crate::RequestAdmission) -> Result<Value> {
        match request {
            Request::ReviewAccountSignOut {..}|Request::DiscardAccountSignOut {..}|Request::SignOutAccount {..}|Request::AccountSignOutStatus {..}=>Err(Failure::Invalid),
            Request::ReviewFolderRules {..}|Request::DiscardFolderRules {..}|Request::SetChatFolderRules {..}|Request::FolderRulesStatus {..}=>Err(Failure::Invalid),
            Request::ReviewPinnedOrder {..}|Request::DiscardPinnedOrder {..}|Request::ReorderPinnedChats {..}|Request::PinnedOrderStatus {..}=>Err(Failure::Invalid),
            Request::ReviewChatLeave {..}|Request::DiscardChatLeave {..}|Request::LeaveChat {..}|Request::ChatLeaveStatus {..}=>Err(Failure::Invalid),
            Request::ReadOwnProfileEdit {account_id}=>self.pinned.read_own_profile_edit(account_id,caller).await,
            Request::ReviewOwnProfileUpdate {account_id,context,change}=>self.pinned.review_own_profile_update(account_id,context,change,caller),
            Request::UpdateOwnProfile {account_id,context}=>self.pinned.update_own_profile(account_id,context,caller).await,
            Request::OwnProfileUpdateStatus {attempt}=>self.pinned.own_profile_update_status(attempt),
            Request::DiscardOwnProfileUpdate {account_id,context}=>self.pinned.discard_own_profile_update(account_id,context),
            #[cfg(target_os="linux")] Request::ReviewClearHistory {thread}=>self.review_clear_history(thread,caller).await,
            #[cfg(target_os="linux")] Request::ClearHistory {thread,context}=>self.clear_history(thread,context,caller).await,
            #[cfg(target_os="linux")] Request::ClearHistoryStatus {attempt}=>self.clear_history_status(attempt),
            #[cfg(not(target_os="linux"))] Request::ReviewClearHistory {..}|Request::ClearHistory {..}|Request::ClearHistoryStatus {..}=>Err(Failure::Unsupported),
            #[cfg(target_os = "linux")]
            Request::ExportChat {thread,format}=>self.pinned.export_chat(thread,format,caller,&self.media).await,
            #[cfg(not(target_os = "linux"))]
            Request::ExportChat {thread,format}=>{let _=(thread,format);Err(Failure::Unsupported)},
            Request::StartFileSelection {thread,session_id,request_key}=>self.ingress.start(thread,session_id,request_key).await,
            Request::ListFileStages {thread,request_key,cursor}=>self.ingress.list(thread,request_key,cursor).await,
            Request::CancelFileSelection {thread,session_id,stage_id}=>self.ingress.cancel(thread,session_id,stage_id).await,
            #[cfg(target_os = "linux")]
            Request::BeginFileImport {thread,session_id,request_key,name,size,purpose}=>self.ingress.begin_import(thread,session_id,request_key,(name,size),purpose,admission.import_origin.clone().ok_or(Failure::Unavailable)?).await,
            #[cfg(target_os = "linux")]
            Request::AppendFileImport {thread,session_id,import_id,offset,chunk}=>self.ingress.append_import(thread,session_id,import_id,offset,chunk,admission.import_origin.as_ref().ok_or(Failure::Unavailable)?).await,
            #[cfg(target_os = "linux")]
            Request::FinishFileImport {thread,session_id,import_id}=>self.ingress.finish_import(thread,session_id,import_id,admission.import_origin.as_ref().ok_or(Failure::Unavailable)?).await,
            #[cfg(target_os = "linux")]
            Request::CancelFileImport {thread,session_id,import_id}=>self.ingress.cancel_import(thread,session_id,import_id,admission.import_origin.as_ref().ok_or(Failure::Unavailable)?).await,
            #[cfg(not(target_os = "linux"))]
            Request::BeginFileImport {thread,session_id,request_key,name,size,purpose}=>{let _=(thread,session_id,request_key,name,size,purpose);Err(Failure::Unsupported)},
            #[cfg(not(target_os = "linux"))]
            Request::AppendFileImport {thread,session_id,import_id,offset,chunk}=>{let _=(thread,session_id,import_id,offset,chunk);Err(Failure::Unsupported)},
            #[cfg(not(target_os = "linux"))]
            Request::FinishFileImport {thread,session_id,import_id}|Request::CancelFileImport {thread,session_id,import_id}=>{let _=(thread,session_id,import_id);Err(Failure::Unsupported)},
            #[cfg(target_os = "linux")]
            Request::EnqueueFile { thread, session_id, stage_id, caption, as_file, spoiler, silent, schedule_at, reply_to } => {
                let (reply_owner, reply) = if let Some(selection) = reply_to {
                    if schedule_at.is_none() { return Err(Failure::Unsupported); }
                    if silent { return Err(Failure::Invalid); }
                    let (owner, reply) = self.capture_staged_reply(&thread, selection, true).await?;
                    (Some(owner), Some(reply))
                } else {
                    (None, None)
                };
                let intent = crate::ingress_fs::Intent { caption, as_file, spoiler, silent, schedule_at, reply };
                self.ingress.send(thread, session_id, stage_id, intent, reply_owner).await
            }
            #[cfg(not(target_os = "linux"))]
            Request::EnqueueFile { thread, session_id, stage_id, caption, as_file, spoiler, silent, schedule_at, reply_to } => {
                let _ = (thread, session_id, stage_id, caption, as_file, spoiler, silent, schedule_at, reply_to);
                Err(Failure::Unsupported)
            }
            #[cfg(target_os = "linux")]
            Request::EnqueueVoice {thread,session_id,stage_id,reply_to}=>self.enqueue_recording(thread,session_id,stage_id,reply_to,ch_core::managed_stage::RecordingKind::Voice).await,
            #[cfg(target_os = "linux")]
            Request::EnqueueVideoNote {thread,session_id,stage_id,reply_to}=>self.enqueue_recording(thread,session_id,stage_id,reply_to,ch_core::managed_stage::RecordingKind::VideoNote).await,
            #[cfg(not(target_os = "linux"))]
            Request::EnqueueVoice {thread,session_id,stage_id,reply_to} | Request::EnqueueVideoNote {thread,session_id,stage_id,reply_to}=>{let _=(thread,session_id,stage_id,reply_to);Err(Failure::Unsupported)},
            #[cfg(target_os = "linux")]
            Request::SendStagedAlbum { thread, session_id, stage_ids, caption, silent, reply_to, schedule_at } => {
                let options = crate::ingress::AlbumOptions { caption, silent, reply_to, schedule_at };
                self.send_staged_album(thread, session_id, stage_ids, options).await
            }
            #[cfg(not(target_os = "linux"))]
            Request::SendStagedAlbum { thread, session_id, stage_ids, caption, silent, reply_to, schedule_at } => {
                let _ = (thread, session_id, stage_ids, caption, silent, reply_to, schedule_at);
                Err(Failure::Unsupported)
            }
            Request::Inventory {} => self.inventory().await,
            Request::GetAppPreferences {} => self.preferences.get().await,
            #[cfg(target_os = "linux")]
            Request::GetDownloadDestination {} => self.download_destination().await,
            #[cfg(target_os = "linux")]
            Request::SetAskDownloadPath { enabled } => self.set_ask_download_path(enabled, caller, admission.import_origin.clone()).await,
            #[cfg(target_os = "linux")]
            Request::ClearDownloadFolder {} => self.clear_download_folder(caller, admission.import_origin.clone()).await,
            #[cfg(target_os = "linux")]
            Request::ChooseDownloadFolder {} => Err(Failure::Invalid),
            Request::GetLocalActivity {thread} => self.get_local_activity(thread).await,
            Request::ClearLocalActivity {thread,user_id,incarnation} => self.clear_local_activity(thread,user_id,incarnation).await,
            #[cfg(target_os = "linux")]
            Request::GetCacheUsage {} => self.cache_usage(None, caller).await,
            #[cfg(target_os = "linux")]
            Request::ClearMediaCache { category } => self.cache_usage(Some(category), caller).await,
            Request::ListRelationshipCategories {} => self.list_relationship_categories().await,
            Request::SaveRelationshipCategories {categories,revision} => self.save_relationship_categories(revision,categories).await,
            Request::ListPersonCategories {account_id,user_id,chat_id} => self.list_person_categories(account_id,user_id,chat_id).await,
            Request::SetPersonCategories {account_id,user_id,chat_id,category_ids,expected_category_ids,expected_target_revision} => {
                self.set_person_categories(account_id,user_id,chat_id,expected_category_ids,expected_target_revision,category_ids).await
            }
            Request::ListRelationshipChats {account_id,archived,category_id} => {
                self.list_relationship_chats(account_id,archived,category_id).await
            }
            Request::GetGhostMode {} => self.ghost_mode().await,
            Request::SetGhostMode { enabled } => self.set_ghost_mode(enabled).await,
            Request::SaveAppPreferences {expected_revision,preferences} => self.preferences.save(expected_revision,preferences).await,
            Request::ReadGroupJoinRequests {thread,limit,cursor}=>self.group_join_requests(thread,crate::chat_flags::GroupJoinRequestOperation::List {limit,cursor}).await,
            Request::CheckGroupJoin {thread,user_id,selection_context}=>self.group_join_requests(thread,crate::chat_flags::GroupJoinRequestOperation::Preview {user_id,context:selection_context}).await,
            Request::AnswerGroupJoin {thread,user_id,context,approve}=>self.group_join_requests(thread,crate::chat_flags::GroupJoinRequestOperation::Answer {user_id,context,approve}).await,
            Request::ReadGroupMemberAdmin {thread,user_id}=>self.group_member_admin(thread,user_id,None).await,
            Request::SetGroupMemberAdmin {thread,context,user_id,admin,rights}=>self.group_member_admin(thread,user_id,Some((context,admin,rights))).await,
            Request::ReadGroupMemberBan {thread,user_id}=>self.group_member_ban(thread,user_id,None).await,
            Request::SetGroupMemberBan {thread,context,user_id,banned}=>self.group_member_ban(thread,user_id,Some((context,banned))).await,
            Request::ReadGroupInviteChoices {thread}=>self.group_member_invite(thread,crate::chat_flags::GroupMemberInviteOperation::Choices).await,
            Request::ReadGroupMemberInvite {thread,choice_context,user_id}=>self.group_member_invite(thread,crate::chat_flags::GroupMemberInviteOperation::Preview {context:choice_context,user_id}).await,
            Request::InviteGroupMember {thread,context,user_id}=>self.group_member_invite(thread,crate::chat_flags::GroupMemberInviteOperation::Invite {context,user_id}).await,
            Request::ReadGroupInviteLink {thread}=>self.group_invite_link(thread,None).await,
            Request::UseGroupInviteLink {thread,context,revoke}=>self.group_invite_link(thread,Some((context,revoke))).await,
            Request::ReadGroupPermissions {thread}=>self.group_permissions(thread,None).await,
            Request::SetGroupPermissions {thread,context,permissions}=>self.group_permissions(thread,Some((context,permissions))).await,
            Request::ReadGroupSlowMode {thread}=>self.group_slow_mode(thread,None).await,
            Request::SetGroupSlowMode {thread,context,seconds}=>self.group_slow_mode(thread,Some((context,seconds))).await,
            Request::ReviewGroupJoin {account_id,link}=>self.group_join(account_id,crate::chat_flags::group_join::Operation::Review {link},caller).await,
            Request::JoinGroupByLink {account_id,context}=>self.group_join(account_id,crate::chat_flags::group_join::Operation::Join {context},caller).await,
            Request::OpenJoinedGroup {account_id,open_context}=>self.open_joined_group(account_id,open_context,caller).await,
            Request::ReadGroupCreateChoices {account_id}=>self.group_create(account_id,crate::chat_flags::group_create::Operation::Choices,caller).await,
            Request::ReviewGroupCreate {account_id,choice_context,user_id,title}=>self.group_create(account_id,crate::chat_flags::group_create::Operation::Review {context:choice_context,user_id,title},caller).await,
            Request::CreateGroup {account_id,context}=>self.group_create(account_id,crate::chat_flags::group_create::Operation::Create {context},caller).await,
            Request::OpenCreatedGroup {account_id,open_context}=>self.open_created_group(account_id,open_context,caller).await,
            Request::ReadGroupMetadata {thread}=>self.group_metadata(thread,None).await,
            Request::StartGroupPhotoSelection {thread,request_key}=>self.start_group_photo_selection(thread,request_key).await,
            Request::GetGroupPhotoSelection {thread,request_key}=>self.ingress.get_photo(thread,request_key).await,
            Request::CancelGroupPhotoSelection {thread,selection}=>{self.chat_flags.invalidate_group_account(&thread.account_id);self.ingress.cancel_photo(thread,selection).await},
            Request::DiscardGroupPhotoSelection {thread,selection}=>{self.chat_flags.invalidate_group_account(&thread.account_id);self.ingress.discard_photo(thread,selection).await},
            Request::ReadGroupPhotoSelection {thread,selection,offset,length}=>self.ingress.read_photo(thread,selection,offset,length).await,
            Request::PreviewGroupPhotoUpload {thread,selection}=>self.group_photo_upload(thread,selection,None).await,
            Request::UploadGroupPhoto {thread,selection,context}=>self.group_photo_upload(thread,selection,Some(context)).await,
            Request::ReadGroupPhoto {thread}=>self.group_photo(thread,None).await,
            Request::RemoveGroupPhoto {thread,context}=>self.group_photo(thread,Some(context)).await,
            Request::SetGroupTitle {thread,context,title}=>self.group_metadata(thread,Some((context,crate::chat_flags::GroupMetadataChange::Title(title)))).await,
            Request::SetGroupAbout {thread,context,about}=>self.group_metadata(thread,Some((context,crate::chat_flags::GroupMetadataChange::About(about)))).await,
            Request::RefreshChatFlags { thread } => self.chat_flags(thread, None).await,
            Request::GetChatNotificationMode { thread } => self.chat_notification_mode(thread).await,
            Request::SetChatNotificationMode { thread, mode, expected_mode, expected_revision } => self.set_chat_notification_mode(thread, mode, expected_mode, expected_revision).await,
            Request::ListChatNotificationExceptions { cursor } => self.chat_notification_exceptions(cursor).await,
            Request::GetChatNotificationSound { thread } => self.chat_notification_sound(thread).await,
            Request::ResetChatNotificationSound { thread, expected_revision } => {
                self.reset_chat_notification_sound(
                    thread, expected_revision, caller, admission.import_origin.clone(),
                ).await
            }
            // The request entry point releases its privacy lease before the dialog.
            Request::ChooseChatNotificationSound { .. } => Err(Failure::Invalid),
            Request::GetChatWallpaper { thread } => {
                self.chat_wallpaper(thread, caller, admission.import_origin.as_ref()).await
            }
            Request::SetChatWallpaper { thread, expected_revision, preset } => {
                self.set_chat_wallpaper(thread, expected_revision, preset, caller, admission.import_origin.clone()).await
            }
            Request::ChooseChatWallpaper { .. } => Err(Failure::Invalid),
            Request::SetChatFlag { thread, session_id, context_token, flag, value, mute_until } => self.chat_flags(thread, Some(crate::chat_flags::Set { session:session_id, token:context_token, change:crate::chat_flags::Change::Flag {flag,value,end:mute_until} })).await,
            Request::SetChatAutoDelete {thread,session_id,context_token,seconds}=>self.chat_flags(thread,Some(crate::chat_flags::Set {session:session_id,token:context_token,change:crate::chat_flags::Change::AutoDelete {seconds}})).await,
            Request::GetPaidReactionBalance {thread,message_id}=>self.reaction_operation(thread,message_id,crate::reactions::Operation::Balance).await,
            Request::RefreshMessagePaidReaction {thread,message_id,count,anonymous}=>self.reaction_operation(thread,message_id,crate::reactions::Operation::PaidRefresh {count,anonymous}).await,
            Request::SendMessagePaidReaction {thread,message_id,session_id,confirmation_token,count,anonymous}=>self.reaction_operation(thread,message_id,crate::reactions::Operation::PaidSend {session:session_id,confirmation:confirmation_token,count,anonymous}).await,
            Request::OpenMessageReactionEffect {thread,message_id,session_id,context_token,key}=>self.reaction_operation(thread,message_id,crate::reactions::Operation::Effect {session:session_id,context:context_token,key}).await,
            Request::RefreshMessageReactions { thread, message_id } => self.reaction_operation(thread,message_id,crate::reactions::Operation::Refresh).await,
            Request::SetMessageReactions { thread, message_id, session_id, context_token, keys } => self.reaction_operation(thread,message_id,crate::reactions::Operation::Set{session:session_id,context:context_token,keys}).await,
            Request::ListMessageReactors { thread, message_id, session_id, context_token, key, cursor } => self.reaction_operation(thread,message_id,crate::reactions::Operation::Who{session:session_id,context:context_token,key,cursor}).await,
            Request::StartMediaDownload { thread, message_id, session_id, request_key, attachment_id } => self.start_media(thread,message_id,attachment_id,session_id,request_key,crate::media::StartKind::Download).await,
            Request::StartMediaSave { thread, message_id, session_id, request_key, attachment_id, choose_destination } => self.start_media(thread,message_id,attachment_id,session_id,request_key,crate::media::StartKind::Save {choose_destination}).await,
            Request::ListMediaJobs { thread, cursor, request_key } => self.list_media(thread,cursor,request_key).await,
            Request::CancelMediaJob { thread, session_id, job_id } => self.cancel_media(thread,session_id,job_id).await,
            Request::CreatePoll { thread, question, options, settings } => self.create_poll(thread, question, options, settings).await,
            Request::VotePoll { thread, message_id, option_ids } => self.poll_action(thread, message_id, crate::polls::Operation::Vote(option_ids)).await,
            Request::ClosePoll { thread, message_id } => self.poll_action(thread, message_id, crate::polls::Operation::Close).await,
            Request::RefreshPoll { thread, message_id } => self.poll_action(thread, message_id, crate::polls::Operation::Refresh).await,
            Request::EditText { thread, message_id, text, entities, caption } => self.edit_text(thread, message_id, text, entities, caption).await,
            Request::DeleteMessages { thread, message_ids, revoke } => self.delete_messages(thread, message_ids, revoke).await,
            Request::PinMessage { thread, message_id, silent } => self.pin_message(thread, message_id, Some(silent)).await,
            Request::UnpinMessage { thread, message_id } => self.pin_message(thread, message_id, None).await,
            Request::ReadFolderManagement {account_id,query}=>self.pinned.read_folder_management(account_id,query,admission).await,
            Request::CreateChatFolder {account_id,context,title,chat_choice_ids}=>self.pinned.mutate_folder(account_id,context,crate::pinned::FolderMutation::Create {title,choices:chat_choice_ids},admission).await,
            Request::RenameChatFolder {account_id,folder_id,context,title}=>self.pinned.mutate_folder(account_id,context,crate::pinned::FolderMutation::Rename {folder:folder_id,title},admission).await,
            Request::DeleteChatFolder {account_id,folder_id,context}=>self.pinned.mutate_folder(account_id,context,crate::pinned::FolderMutation::Delete {folder:folder_id},admission).await,
            Request::SetChatFolderChats {account_id,folder_id,context,add_choice_ids,remove_member_ids}=>self.pinned.mutate_folder(account_id,context,crate::pinned::FolderMutation::Set {folder:folder_id,add:add_choice_ids,remove:remove_member_ids},admission).await,
            Request::SetMaxChatFolderRules {account_id,folder_id,context,rules}=>self.pinned.mutate_folder(account_id,context,crate::pinned::FolderMutation::Rules {folder:folder_id,rules},admission).await,
            Request::ListChatFolders {account_id}=>self.pinned.list_chat_folders(account_id).await,
            Request::ListLocalFolders {} => self.list_local_folders().await,
            Request::SaveLocalFolders { revision, folders } => self.save_local_folders(revision, folders).await,
            Request::ListLocalFolderChats { folder_id, query, cursor } => self.list_local_folder_chats(folder_id, query, cursor).await,
            Request::GetLocalFolderMembership { thread } => self.get_local_folder_membership(thread).await,
            Request::SetLocalFolderMembership { thread, folder_id, revision, member } =>
                self.set_local_folder_membership(thread, folder_id, revision, member).await,
            Request::RefreshChatFolders {account_id,context}=>self.pinned.refresh_chat_folders(account_id,context,admission).await,
            Request::ListFolderChats {account_id,folder_id,context,query}=>self.pinned.list_folder_chats(account_id,folder_id,context,query).await,
            Request::ListChats {
                account_id,
                archived,
            } => {
                self.account(&account_id).await?;
                self.read(move |db| {
                    let snapshot = db.conn().unchecked_transaction().map_err(ch_db::Error::from)?;
                    let chats = ch_db::list_conversations(&snapshot, &account_id, archived)?;
                    Ok(Value::Array(projection::cached_chats(&snapshot, chats)?))
                })
                .await
            }
            Request::SampleHistoryBefore { thread, before_at } => self.pinned.sample_history_before(thread, before_at).await,
            Request::History {
                thread,
                limit,
                window,
            } => {
                self.thread(&thread).await?;
                let h = self.history.clone();
                let ck = thread.chat_key();
                #[cfg(target_os = "linux")]
                let remember_read_anchor = matches!(window, Window::Latest | Window::Refresh);
                let page = match window {
                    Window::Latest => h.open(&ck, limit).await?,
                    Window::Refresh => h.refresh(&ck, limit).await?,
                    Window::Older { before } => h.older(&ck, before.as_deref(), limit).await?,
                    Window::Newer { after } => h.newer(&ck, &after, limit).await?,
                };
                #[cfg(target_os = "linux")]
                if remember_read_anchor {
                    return self.project_original_read_history(page, thread).await;
                }
                self.project_reaction_history(page).await
            }
            Request::MarkConversationRead { thread, selection } => {
                self.mark_conversation_read(thread, selection).await
            }
            #[cfg(target_os = "linux")]
            Request::ListUnreadAttention { thread, kind } => {
                self.pinned.unread_attention(thread.clone(), kind, crate::pinned::unread_attention::Action::List,
                    self.action_lock(&thread).await?).await
            }
            #[cfg(target_os = "linux")]
            Request::OpenUnreadAttention { thread, kind, review_id, message_id, limit } => {
                self.pinned.unread_attention(thread.clone(), kind, crate::pinned::unread_attention::Action::Open { review_id, message_id, limit },
                    self.action_lock(&thread).await?).await
            }
            #[cfg(target_os = "linux")]
            Request::MarkUnreadAttentionRead { thread, kind, review_id, message_ids } => {
                self.pinned.unread_attention(thread.clone(), kind, crate::pinned::unread_attention::Action::Mark { review_id, message_ids },
                    self.action_lock(&thread).await?).await
            }
            #[cfg(not(target_os = "linux"))]
            Request::ListUnreadAttention {..} | Request::OpenUnreadAttention {..} | Request::MarkUnreadAttentionRead {..} => Err(Failure::Unsupported),
            Request::FillGap { thread, gap_id } => {
                let (c, _) = self.thread(&thread).await?;
                let id = gap_id
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(Failure::Invalid)?;
                let topic = thread.topic_id.clone().unwrap_or_default();
                self.read(move |db| {
                    if ch_db::list_history_gaps(db.conn(), c.id, &topic)?
                        .iter()
                        .any(|g| g.id == id)
                    {
                        Ok(())
                    } else {
                        Err(Failure::Missing)
                    }
                })
                .await?;
                Ok(json!({"closed":self.history.fill_gap(&thread.chat_key(),id).await?.closed}))
            }
            Request::Search {
                thread,
                query,
                offset,
                limit,
                utc_offset_minutes,
                context,
            } => self.pinned.search_cache(thread,query,offset,limit,utc_offset_minutes,context).await,
            Request::SearchAll {account_id,query,offset,utc_offset_minutes}=>self.pinned.search_global(account_id,query,offset,utc_offset_minutes).await,
            Request::OpenCachedMessage {thread,message_id,limit,context}=>self.pinned.open_cached(thread,message_id,limit,context).await,
            #[cfg(target_os = "linux")]
            Request::OpenServicePin {thread,selection,history_generation,target_message_id,limit}=>{
                self.pinned.open_service_pin(thread,selection,history_generation,target_message_id,limit,caller).await
            },
            #[cfg(not(target_os = "linux"))]
            Request::OpenServicePin {thread:_,selection:_,history_generation:_,target_message_id:_,limit:_}=>Err(Failure::Unsupported),
            Request::OpenCachedMedia {thread,selection,attachment_id,gallery_fingerprint}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.cached_media.open(thread,selection,attachment_id,gallery_fingerprint,owner).await
            },
            Request::CloseCachedMedia {session_id}=>self.cached_media.close_session(&session_id),
            Request::OpenChatThumbnail {thread,thumbnail}=>{
                // Native origin rotates on page navigation. Browser dispatch
                // instead supplies the original authenticated socket lifetime.
                let caller=admission.import_origin.as_ref().map_or(caller,crate::FileImportOrigin::liveness);
                self.cached_media.open_chat_thumbnail(thread,thumbnail,caller).await
            },
            Request::OpenChatAvatar {thread}=>{
                let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
                self.pinned.open_chat_avatar(thread,owner).await
            },
            Request::GetComposerDraft {thread} => self.composer_draft(thread).await,
            Request::SaveComposerDraft {thread,expected_revision,edit} => self.save_composer_draft(thread,expected_revision,edit).await,
            Request::SyncComposerDraft {thread,expected_revision} => self.sync_composer_draft(thread,expected_revision).await,
            Request::EnqueueText { thread, text, entities, reply_to, silent, schedule_at } => self.enqueue_text(thread,text,entities,reply_to,silent,schedule_at).await,
            Request::SearchMedia {thread,kind,query,limit,cursor}=>self.pinned.search_media(thread,kind,query,limit,cursor).await,
            Request::ListChatTopics {thread,source,limit,cursor}=>self.pinned.topics(thread,source,limit,cursor).await,
            Request::GetChatTopic {thread}=>self.pinned.get_topic(thread).await,
            Request::ListScheduledMessages {thread}=>self.pinned.list_scheduled(thread).await,
            Request::EditScheduledMessage {thread,selection,text,schedule_at}=>self.pinned.edit_scheduled(thread,selection,text,schedule_at).await,
            Request::DeleteScheduledMessage {thread,selection}=>self.pinned.delete_scheduled(thread,selection).await,
            Request::SendScheduledMessageNow {thread,selection}=>self.pinned.send_scheduled_now(thread,selection).await,
            Request::CreateChatTopic {thread,title,icon_color,action_context}=>self.pinned.create_topic(thread,title,icon_color,action_context).await,
            Request::EditChatTopic {thread,patch,action_context}=>self.pinned.edit_topic(thread,patch,action_context).await,
            Request::PinChatTopic {thread,pinned,action_context}=>self.pinned.pin_topic(thread,pinned,action_context).await,
            Request::ListChatMembers {thread,filter,limit,cursor}=>self.pinned.list_members(thread,filter,limit,cursor).await,
            Request::ListCommonChats {account_id,user_context,limit}=>self.pinned.common_chats(account_id,user_context,limit).await,
            Request::ListProfileStories {account_id,user_context}=>self.pinned.profile_stories(account_id,user_context,None).await,
            Request::OpenProfileStory {account_id,user_context,story_id}=>self.pinned.profile_stories(account_id,user_context,Some(story_id)).await,
            Request::ListBlockedUsers {account_id,limit,cursor}=>self.pinned.blocked_users(account_id,limit,cursor).await,
            Request::SetUserBlocked {account_id,user_id,user_context,blocked}=>self.pinned.set_user_blocked(account_id,user_id,user_context,blocked).await,
            Request::ListSavedGifs {account_id}=>self.pinned.list_saved_gifs(account_id).await,
            Request::ListThreadGifs {thread}=>self.pinned.list_thread_gifs(thread).await,
            Request::SearchGifs {account_id,query,cursor,thread}=>self.pinned.search_gifs(account_id,query,cursor,thread).await,
            Request::SendGif {thread,context,gif_id}=>self.pinned.send_gif(thread,context,gif_id).await,
            Request::ListEmojiPacks {account_id}=>self.pinned.list_emoji_packs(account_id).await,
            Request::OpenEmojiPack {account_id,context,pack_id}=>self.pinned.open_emoji_pack(account_id,context,pack_id).await,
            Request::OpenEmojiMedia {account_id,source}=>self.pinned.open_emoji_media(account_id,source).await,
            Request::OpenSavedGif {account_id,context,gif_id,mode}=>self.pinned.open_saved_gif(account_id,context,gif_id,mode).await,
            Request::OpenStickerClip {account_id,sticker_id,clip_context}=>self.pinned.open_sticker_clip(account_id,sticker_id,clip_context,self.cached_media.clone()).await,
            Request::OpenProfilePhoto {account_id,photo_context}=>self.pinned.open_profile_photo(account_id,photo_context,self.cached_media.clone(),caller).await,
            Request::OpenStickerThumbnail {account_id,sticker_id,preview_context}=>self.pinned.open_sticker_thumbnail(account_id,sticker_id,preview_context,self.cached_media.clone()).await,
            Request::ListStickerChoices {account_id,source,send_target}=>self.pinned.list_sticker_choices_target(account_id,source,send_target).await,
            Request::SearchStickerPacks {account_id,query}=>self.pinned.search_sticker_packs(account_id,query).await,
            Request::ListInstalledStickerPacks {account_id}=>self.pinned.list_installed_sticker_packs(account_id).await,
            Request::GetStickerChoicePack {account_id,sticker_id,choice_pack_context,send_target}=>self.pinned.get_sticker_choice_pack(account_id,sticker_id,choice_pack_context,send_target).await,
            Request::SetStickerPackInstalled {account_id,pack_id,management_context,installed}=>self.pinned.set_sticker_pack_installed(account_id,pack_id,management_context,installed).await,
            Request::GetStickerPackChoices {account_id,pack_id,pack_context,send_target}=>self.pinned.get_sticker_pack_choices(account_id,pack_id,pack_context,send_target).await,
            Request::ListStickerSendReceipts {account_id,limit,cursor}=>self.pinned.list_sticker_send_receipts(account_id,limit,cursor).await,
            Request::EnqueueSticker(intent)=>self.pinned.sticker_admission(intent,true).await,
            Request::GetStickerAdmission(intent)=>self.pinned.sticker_admission(intent,false).await,
            Request::SetStickerFavorite {account_id,sticker_id,action_context,favorite}=>self.pinned.set_sticker_favorite(account_id,sticker_id,action_context,favorite).await,
            Request::ListAccountSessions {account_id}=>self.pinned.list_account_sessions(account_id).await,
            Request::GetAccountPrivacy {account_id}=>self.pinned.account_control(account_id,AccountControl::GetPrivacy,caller).await,
            Request::SetAccountPrivacy {account_id,key,value}=>self.pinned.account_control(account_id,AccountControl::SetPrivacy {key,value},caller).await,
            Request::GetAccountTwoFactor {account_id}=>self.pinned.account_control(account_id,AccountControl::GetTwoFactor,caller).await,
            Request::SetAccountTwoFactor {account_id,current_password,new_password,hint,email}=>self.pinned.account_control(account_id.clone(),
                AccountControl::SetTwoFactor(ch_protocol::methods::TwoFactorSetParams {account_id,current_password,new_password,hint,email}),caller).await,
            Request::TerminateAccountSessions {account_id,session_context,session_id}=>self.pinned.terminate_account_sessions(account_id,session_context,session_id).await,
            Request::LookupUsername {account_id,username}=>self.pinned.lookup_contact(account_id,username,false).await,
            Request::LookupPhone {account_id,phone}=>self.pinned.lookup_contact(account_id,phone,true).await,
            Request::SetContact {account_id,user_id,contact_context,change}=>self.pinned.set_contact(account_id,user_id,contact_context,change).await,
            Request::ReviewMessageForward {thread,selection,query,additional_sources}=>self.pinned.review_message_forward(thread,selection,query,additional_sources).await,
            Request::ForwardMessage {thread,context,target_chat_id}=>self.pinned.forward_message(thread,context,target_chat_id).await,
            Request::ForwardMessageToChats {thread,context,target_chat_ids,drop_author,message_count}=>self.pinned.forward_to_chats(thread,context,target_chat_ids,drop_author,message_count,caller).await,
            Request::ListMessageReaders {thread,selection}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.message_readers(thread,selection,owner).await
            },
            Request::ListMessageEditHistory {thread,selection,before}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.list_edit_history(thread,selection,owner,before).await
            },
            Request::TranslateMessage {thread,selection,to_language}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.translate_message(thread,selection,owner,to_language).await
            },
            Request::TranscribeMessage {thread,selection}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.transcribe_message(thread,selection,owner).await
            },
            Request::PressBotButton {thread,selection,button}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.press_bot_button(thread,selection,owner,button).await
            },
            Request::ListBotCommands {source}=>{
                let owner=match &source {crate::pinned::BotCommandSource::Sender {thread,selection,..}=>Some(self.text_admissions.replies.resolve(&thread.account_id,selection)?),_=>None};
                self.pinned.bot_commands(source,owner).await
            },
            Request::ListMessageReplies {thread,selection,limit,cursor}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.message_replies(thread,selection,owner,limit,cursor).await
            },
            Request::GetOwnProfile {account_id}=>self.pinned.own_profile(account_id).await,
            Request::GetSenderProfile {thread,selection}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.sender_profile(thread,selection,owner).await
            },
            Request::GetMentionProfile {thread,selection,mention}=>{
                let owner=self.text_admissions.replies.resolve(&thread.account_id,&selection)?;
                self.pinned.mention_profile(thread,selection,owner,mention).await
            },
            #[cfg(target_os = "linux")]
            Request::SendChannelComment {thread,selection,context,text,entities} => {
                let guard = self.action_lock(&thread).await?;
                self.pinned.send_channel_comment(thread,selection,context,text,entities,caller,guard).await
            }
            #[cfg(not(target_os = "linux"))]
            Request::SendChannelComment {..} => Err(Failure::Unsupported),
            Request::ListPinnedMessages {thread,limit,cursor}=>self.pinned.list(thread,limit,cursor).await,
            Request::ListOutbox { thread } => {
                self.thread(&thread).await?;
                let outbox = self.outbox.clone();
                blocking(move || {
                    Ok(Value::Array(
                        outbox
                            .list_thread(&thread.account_id, &thread.chat_id, thread.topic_id.as_deref())?
                            .into_iter()
                            .filter(|i| matches!(i.kind, OutboxKind::SendText | OutboxKind::SendFile))
                            .map(projection::outbox)
                            .collect(),
                    ))
                })
                .await
            }
            Request::CancelOutbox { thread, id } => self.update_outbox(thread, id, false).await,
            Request::RetryOutbox { thread, id } => self.update_outbox(thread, id, true).await,
            Request::AddAccount {
                plugin_id,
                label,
                settings,
            } => {
                let row = self
                    .core
                    .accounts()
                    .add(NewAccount {
                        plugin_id,
                        label,
                        settings,
                        account_id: None,
                        start: true,
                    })
                    .await?;
                Ok(json!({"accountId":row.account_id}))
            }
            Request::GetSettings { account_id } => {
                let s = self.core.accounts().settings(&account_id).await?;
                Ok(json!({"values":s.values,"secretsSet":s.secrets_set}))
            }
            Request::SaveSettings { account_id, values } => {
                self.core
                    .accounts()
                    .set_settings(&account_id, values)
                    .await?;
                Ok(Value::Null)
            }
            Request::GetAuthStep { account_id } => {
                let a = self.account(&account_id).await?;
                let cache = self.steps.lock().unwrap_or_else(|e| e.into_inner());
                Ok(cache
                    .get(&account_id)
                    .filter(|(p, _)| p == &a.plugin_id)
                    .map_or(Value::Null, |(_, s)| projection::auth(s)))
            }
            Request::BeginAuth { account_id, method } => {
                let a = self.account(&account_id).await?;
                let _lock = self.lock_auth(&account_id).await;
                let p = self
                    .core
                    .host()
                    .plugin(&a.plugin_id)
                    .ok_or(Failure::Missing)?;
                if !p
                    .state
                    .capabilities()
                    .ok_or(Failure::Unavailable)?
                    .has("auth.interactive")
                {
                    return Err(Failure::Unsupported);
                }
                if !p
                    .info
                    .manifest
                    .is_some_and(|m| m.auth_methods.iter().any(|v| v.as_str() == method))
                {
                    return Err(Failure::Invalid);
                }
                self.clear_auth(&account_id);
                let params = AuthBeginParams { account_id, method };
                self.core
                    .host()
                    .call::<_, Empty>(&a.plugin_id, "auth.begin", &params)
                    .await
                    .map_err(|e| Failure::from(&e))?;
                Ok(Value::Null)
            }
            Request::SubmitAuth {
                account_id,
                flow,
                step_id,
                value,
            } => {
                let a = self.account(&account_id).await?;
                let _lock = self.lock_auth(&account_id).await;
                self.check_step(&a, &flow, Some(&step_id))?;
                if flow == "two_factor" && (value.is_empty() || value.len() > 256) {
                    return Err(Failure::Invalid);
                }
                self.core
                    .host()
                    .call::<_, Empty>(
                        &a.plugin_id,
                        "auth.submit",
                        &AuthSubmitParams {
                            account_id,
                            flow,
                            step_id,
                            value,
                        },
                    )
                    .await
                    .map_err(|e| Failure::from(&e))?;
                Ok(Value::Null)
            }
            Request::CancelAuth { account_id, flow } => {
                let a = self.account(&account_id).await?;
                let _lock = self.lock_auth(&account_id).await;
                self.check_step(&a, &flow, None)?;
                self.core
                    .host()
                    .call::<_, Empty>(
                        &a.plugin_id,
                        "auth.cancel",
                        &AuthCancelParams {
                            account_id: account_id.clone(),
                            flow,
                        },
                    )
                    .await
                    .map_err(|e| Failure::from(&e))?;
                self.clear_auth(&account_id);
                Ok(Value::Null)
            }
        }
    }

    async fn lock_auth(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = self
            .auth_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(id.to_owned())
            .or_default()
            .clone();
        lock.lock_owned().await
    }
    fn clear_auth(&self, id: &str) {
        self.steps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        events::notify(&self.changes, id);
    }
    fn check_step(&self, a: &AccountRow, flow: &str, step: Option<&str>) -> Result<()> {
        let cache = self.steps.lock().unwrap_or_else(|e| e.into_inner());
        if cache.get(&a.account_id).is_some_and(|(owner, s)| {
            owner == &a.plugin_id && s.flow == flow && step.is_none_or(|id| s.step_id == id)
        }) {
            Ok(())
        } else {
            Err(Failure::Conflict)
        }
    }

    async fn update_outbox(&self, thread: Thread, id: String, retry: bool) -> Result<Value> {
        if !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || thread.topic_id.as_deref().is_some_and(|id| !is_valid_id(id))
        {
            return Err(Failure::Invalid);
        }
        let fetch = {
            let scope = thread.clone();
            let outbox = self.outbox.clone();
            move || -> Result<_> {
                outbox.get_by_client_id(&id)?
                    .filter(|i| i.account_id == scope.account_id && i.chat_id == scope.chat_id && i.topic_id == scope.topic_id)
                    .ok_or(Failure::Missing)
            }
        };
        let snapshot = fetch.clone();
        let kind = blocking(move || Ok(snapshot()?.kind)).await?;
        let guard = match kind {
            OutboxKind::SendText => { self.thread(&thread).await?; None }
            OutboxKind::SendFile if retry => return Err(Failure::Unsupported),
            OutboxKind::SendFile => {
                let owner = self.account(&thread.account_id).await?;
                Some(self.core.accounts().storage_lease(&owner).await?.1)
            }
            _ => return Err(Failure::Missing),
        };
        let outbox = self.outbox.clone();
        self.core.ingest().with_metadata(move || {
            let _guard = guard;
            let item = fetch()?;
            if item.kind != kind { return Err(Failure::Missing); }
            if retry && item.retry_blocked { return Err(Failure::Unsupported); }
            Ok(projection::outbox(if retry {
                outbox.retry(item.id)?
            } else {
                outbox.cancel(item.id)?
            }))
        })
        .await?
    }
}

pub(crate) fn validate_spans(text: &str, entities: &[Entity]) -> Result<()> {
    let mut boundaries = vec![0u64];
    let mut pos = 0;
    for c in text.chars() {
        pos += c.len_utf16() as u64;
        boundaries.push(pos);
    }
    for e in entities {
        let end = e.offset.checked_add(e.length).ok_or(Failure::Invalid)?;
        if e.length == 0
            || boundaries.binary_search(&e.offset).is_err()
            || boundaries.binary_search(&end).is_err()
        {
            return Err(Failure::Invalid);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ch_db::types::TopicRow;
    use std::path::Path;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closed_topic_remains_readable_and_cannot_enqueue() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let app = App::demo(&repo).await.unwrap();
        let account = app
            .core
            .accounts()
            .add(NewAccount::new("fake").no_start())
            .await
            .unwrap()
            .account_id;
        let key = json!({"accountId":account,"chatId":"closed-topic-test","topicId":"closed"});
        app.read(move |db| {
            let chat = ConversationRow {
                account_id: account,
                chat_id: "closed-topic-test".into(),
                kind: "group".into(),
                can_post: Some(true),
                ..Default::default()
            };
            let conversation_id = ch_db::insert_conversation(db.conn(), &chat)?;
            ch_db::insert_topic(
                db.conn(),
                &TopicRow {
                    conversation_id,
                    topic_id: "closed".into(),
                    title: "Closed".into(),
                    closed: true,
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let history=app.request(json!({"method":"history","params":{"thread":key,"window":{"kind":"latest"},"limit":5}})).await;
        assert_eq!(history["ok"], true);
        let send = app
            .request(json!({"method":"enqueueText","params":{"thread":key,"text":"closed topic"}}))
            .await;
        assert_eq!(send["error"]["code"], "conflict");
        let items = app
            .request(json!({"method":"listOutbox","params":{"thread":key}}))
            .await;
        assert_eq!(items["value"], json!([]));
        app.shutdown().await;
    }
}
