//! MCP Nextcloud Talk tools (#441): `list_talk_rooms` (read,
//! default on) and `create_talk_room` (write, default off).
//!
//! Talk is OCS-only, so both tools are gated on a connected real
//! Nextcloud whose capability snapshot includes the Talk app.
//! Rooms aren't cached locally (the in-app sidebar polls too), so
//! the list tool is a live OCS call.
//!
//! ## Guest-email side effect
//!
//! Adding a participant that is not a user on the Nextcloud makes
//! Talk email that address a guest-invite link **immediately** —
//! that's a server behaviour, not something Unkai can hold back.
//! `create_talk_room` therefore classifies each requested
//! participant via the sharees lookup first (user id where
//! possible — no email goes out for those) and its description
//! warns about the rest.

use std::collections::HashMap;
use std::sync::Arc;

use rmcp::ErrorData;
use rmcp::model::{CallToolResult, JsonObject};
use serde_json::{Value, json};
use unkai_backend::nextcloud::promote_email_to_user_if_internal;
use unkai_nextcloud::{CreateRoomOptions, ParticipantSource, RoomType, Session, TalkRoom};

use crate::nc::{nc_session, resolve_nc_account};
use crate::registry::{NextcloudFeature, ToolAccess, ToolContext, ToolDescriptor, ToolRegistry};
use crate::util::{internal, json_result, optional_addresses, optional_bool, required_str, schema};

pub(crate) fn register_talk_tools(registry: &mut ToolRegistry) {
    registry.register(
        ToolDescriptor {
            id: "list_talk_rooms",
            category: "talk",
            access: ToolAccess::Read,
            requires: Some(NextcloudFeature::Talk),
            description:
                "List the user's Nextcloud Talk conversations, including each room's join \
                 web_url.",
        },
        schema(json!({
            "type": "object",
            "properties": {
                "nextcloud_account_id": {
                    "type": "string",
                    "description": "Which connected Nextcloud to ask. Only needed when several offer Talk."
                }
            }
        })),
        Arc::new(|ctx, args| Box::pin(list_talk_rooms(ctx, args))),
    );

    registry.register(
        ToolDescriptor {
            id: "create_talk_room",
            category: "talk",
            access: ToolAccess::Write,
            requires: Some(NextcloudFeature::Talk),
            description:
                "Create a Nextcloud Talk room and return its join web_url. Participants are \
                 matched against the Nextcloud's users by email; anyone without an account \
                 there is added as a guest, and IMPORTANT: the server immediately emails \
                 guests an invite link when they are added. Set public=true for a room \
                 joinable by anyone with the link.",
        },
        schema(json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Display name of the new room."
                },
                "participant_emails": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "People to add. Nextcloud users are added silently; everyone else gets a guest-invite email from the server right away."
                },
                "public": {
                    "type": "boolean",
                    "description": "Anyone with the link may join (guest access). Default false: participants only."
                },
                "nextcloud_account_id": {
                    "type": "string",
                    "description": "Which connected Nextcloud to create the room on. Only needed when several offer Talk."
                }
            }
        })),
        Arc::new(|ctx, args| Box::pin(create_talk_room(ctx, args))),
    );
}

fn room_json(room: &TalkRoom) -> Value {
    json!({
        "token": room.token,
        "name": room.display_name,
        "type": match room.room_type {
            RoomType::OneToOne => "one-to-one",
            RoomType::Group => "group",
            RoomType::Public => "public",
            RoomType::Changelog => "changelog",
            RoomType::Other => "other",
        },
        "web_url": room.web_url,
        "is_archived": room.is_archived,
    })
}

/// Add people who have an account on the Nextcloud as users, so that they
/// get no mail with a guest link.
async fn classify_participants(session: &Session, emails: Vec<String>) -> Vec<ParticipantSource> {
    let mut known = HashMap::new();
    let mut out = Vec::with_capacity(emails.len());
    for email in emails {
        let source = ParticipantSource::Email(email);
        out.push(promote_email_to_user_if_internal(session, &source, &mut known).await);
    }
    out
}

// ── Handlers ────────────────────────────────────────────────────

async fn list_talk_rooms(
    ctx: ToolContext,
    args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let account = resolve_nc_account(&ctx, &args, NextcloudFeature::Talk)?;
    let session = nc_session(&account)?;
    let rooms = unkai_nextcloud::list_rooms(&session)
        .await
        .map_err(|e| internal(format!("Talk room listing failed: {e}")))?;

    Ok(json_result(json!({
        "nextcloud_account_id": account.id,
        "result_count": rooms.len(),
        "rooms": rooms.iter().map(room_json).collect::<Vec<_>>(),
    })))
}

async fn create_talk_room(
    ctx: ToolContext,
    args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let name = required_str(&args, "name")?;
    let participant_emails = optional_addresses(&args, "participant_emails")?;
    let public = optional_bool(&args, "public")?.unwrap_or(false);
    let account = resolve_nc_account(&ctx, &args, NextcloudFeature::Talk)?;
    let session = nc_session(&account)?;

    let participants = classify_participants(&session, participant_emails).await;
    let guest_count = participants
        .iter()
        .filter(|p| matches!(p, ParticipantSource::Email(_)))
        .count();

    let room = unkai_nextcloud::create_room(
        &session,
        &name,
        &participants,
        CreateRoomOptions {
            // Talk wire values: 3 = public (joinable via link),
            // 2 = group (participants only).
            room_type: Some(if public { 3 } else { 2 }),
            object_type: None,
            object_id: None,
        },
    )
    .await
    .map_err(|e| internal(format!("Talk room creation failed: {e}")))?;

    let mut result = json!({
        "status": "room_created",
        "nextcloud_account_id": account.id,
        "room": room_json(&room),
    });
    if guest_count > 0 {
        result["note"] = json!(format!(
            "{guest_count} participant(s) have no account on the Nextcloud and were added \
             as guests — the server has emailed them an invite link."
        ));
    }
    Ok(json_result(result))
}
