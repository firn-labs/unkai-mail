//! Shims for `unkai_commands::talk`, see [`super`].

use tauri::State;
use unkai_commands as cmds;
use unkai_core::UnkaiError;

use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn add_talk_participant(
    nc_id: String,
    room_token: String,
    participant: unkai_nextcloud::ParticipantSource,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::add_talk_participant(nc_id, room_token, participant, &h.ctx.cache).await
}

#[tauri::command]
pub async fn add_talk_participants(
    nc_id: String,
    room_token: String,
    participants: Vec<unkai_nextcloud::ParticipantSource>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::add_talk_participants(nc_id, room_token, participants, &h.ctx.cache).await
}

#[allow(clippy::too_many_arguments)] // Tauri command: invoke parameters plus the profile-routing pair
#[tauri::command]
pub async fn create_talk_room(
    nc_id: String,
    room_name: String,
    participants: Vec<unkai_nextcloud::ParticipantSource>,
    object_type: Option<String>,
    object_id: Option<String>,
    room_type: Option<u8>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<unkai_nextcloud::TalkRoom, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::create_talk_room(
        nc_id,
        room_name,
        participants,
        object_type,
        object_id,
        room_type,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub async fn delete_talk_room(
    nc_id: String,
    room_token: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::delete_talk_room(nc_id, room_token, &h.ctx.cache).await
}

#[tauri::command]
pub async fn list_talk_rooms(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<unkai_nextcloud::TalkRoom>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::list_talk_rooms(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn rename_talk_room(
    nc_id: String,
    room_token: String,
    new_name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::rename_talk_room(nc_id, room_token, new_name, &h.ctx.cache).await
}

#[tauri::command]
pub async fn set_talk_room_public(
    nc_id: String,
    room_token: String,
    public: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::talk::set_talk_room_public(nc_id, room_token, public, &h.ctx.cache).await
}
