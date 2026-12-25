//! Address table for [`crate::version::STEAM_FINAL`] (RVAs, image base 0x140000000).
//!
//! Every entry says what is there; names come from the symbols shipped with the
//! game (MK10.pdb), call sites were found by disassembling their callers.

/// A `call rel32` instruction we redirect, with the function it must call.
#[derive(Debug, Clone, Copy)]
pub struct CallSite {
    /// RVA of the `E8 rel32` instruction.
    pub at: u32,
    /// RVA of the function the original instruction calls; checked before patching.
    pub target: u32,
}

/// Only the decision inside CreateSaveDataRecordingFile, not the settings UI.
pub const RECORD_THIS_MATCH: CallSite = CallSite {
    at: 0x0038_0b2e,
    target: 0x0049_e360,
};

/// `CreateSaveDataRecordingFile` → `MatchRecordingSaveData::AddTemporaryRecording`:
/// the game starts writing a match recording (the fight is loading).
pub const RECORDING_STARTED: CallSite = CallSite {
    at: 0x0038_0c3a,
    target: 0x0068_9360,
};

/// A `lea rcx, [rip+disp32]` loading a function pointer we wrap.
#[derive(Debug, Clone, Copy)]
pub struct LeaSite {
    /// RVA of the 7-byte `48 8D 0D disp32` instruction.
    pub at: u32,
    /// RVA of the function it loads; checked before patching.
    pub target: u32,
}

/// `FGSaveDataManager::SaveMatchRecordingData` → `PushSaveOperation(SaveDataRecord&, type)`:
/// the game queues the recording file for saving. `SaveDataRecord`: `+0x10` `u32 BufferSize`
/// (file = 13-byte header + BufferSize), `+0x28` `char szFileName[]` (`RecentRecordingN`).
pub const RECORDING_SAVING: CallSite = CallSite {
    at: 0x0013_da20,
    target: 0x0013_85d0,
};
pub const SAVE_RECORD_BUFFER_SIZE: usize = 0x10;
pub const SAVE_RECORD_FILE_NAME: usize = 0x28;
pub const SAVE_RECORD_FILE_NAME_MAX: usize = 0x50;

/// `SaveMatchRecordingData` passes `OnSaveRecordingComplete(int result, int progress)`
/// as the save callback; (0, 0) means the file is on disk.
pub const RECORDING_SAVED: LeaSite = LeaSite {
    at: 0x0013_d9c4,
    target: 0x0013_7070,
};

/// `TArray<QueuedLoadSave> GLoadSaveQueue` (`{data, count, max}`); the head entry
/// `+0x30` is the name of the file being saved.
pub const LOAD_SAVE_QUEUE: u32 = 0x0330_3510;
pub const QUEUED_FILE_NAME: usize = 0x30;

/// `GAME_INFO* GGameInfo` and `GAME_INFO.mbCachedWithinOnline_HACK` (non-zero online).
pub const GAME_INFO_PTR: u32 = 0x0331_6848;
pub const GAME_INFO_ONLINE: usize = 0xa8;

/// `MKOnline_GetPlayerName(int slot, char* buf, uint size)`: online name of a match
/// slot, the Steam ID as decimal text on Steam.
pub const GET_ONLINE_PLAYER_NAME: u32 = 0x005e_30f0;

/// Import thunk `SteamFriends()` of steam_api64 and `ISteamFriends` vtable offsets.
pub const STEAM_FRIENDS: u32 = 0x0215_1c86;
pub const FRIENDS_REQUEST_USER_INFORMATION: usize = 0xf8; // (id, bNameOnly) -> bool pending
pub const FRIENDS_GET_PERSONA_NAME: usize = 0x38; // (id) -> UTF-8

// ---- game thread ----

/// `FEngineLoop::Tick` → `DesyncTracker::StartOfFrame`: called once per frame on the
/// game thread; the plugin runs its queued work here.
pub const FRAME_START: CallSite = CallSite {
    at: 0x0002_a010,
    target: 0x00c7_48d0,
};

// ---- playback (the game's replay menu, `SavedRecordingMenu::PlaybackFile`, without the file) ----

/// `FG_GAME_INFO* GFGGameInfo`.
pub const FG_GAME_INFO_PTR: u32 = 0x030d_ba00;
/// `FG_GAME_INFO.mPlayers`: `PLAYER_INFO*[2]`.
pub const FGI_PLAYERS: usize = 0x1968;
/// `FG_GAME_INFO.mGameMode`: -1 in the menus.
pub const FGI_GAME_MODE: usize = 0x198c;
/// `FG_GAME_INFO.mActivePlaybackHeader`: `MatchRecordingHeader*`.
pub const FGI_PLAYBACK_HEADER: usize = 0x1948;
/// `MatchRecordingSaveData::mCurrentMatchRecordingBuffer`: `TArray<uchar>` `{data, num, max}`.
pub const RECORDING_BUFFER: u32 = 0x0332_3420;
/// `TArray<uchar>::Reserve(int)`, `TArray<uchar>::Add(int)` (game allocator).
pub const TARRAY_RESERVE: u32 = 0x0013_cb00;
pub const TARRAY_ADD: u32 = 0x000f_0e90;
/// `PLAYER_INFO::SetCharacter(const char*)` (`char_<fighter>_<costume>`).
pub const SET_CHARACTER: u32 = 0x0055_d590;
/// `SetupMatchPlayback(TArray<uchar>&)`: installs `MatchInputPlayback`, switches to the fight.
pub const SETUP_MATCH_PLAYBACK: u32 = 0x0039_c070;
/// `RestartMatchReplay` («Rewatch» after a replay) → `LoadMatchRecordingData(pad, header)`:
/// replaced so the rewatch uses the recording in memory instead of a save slot.
pub const REWATCH_LOAD: CallSite = CallSite {
    at: 0x0039_7097,
    target: 0x0013_5530,
};
/// `MatchRecordingHeader` size and fields.
pub const HEADER_SIZE: usize = 0x128;
pub const HDR_P1: usize = 0x04;
pub const HDR_P2: usize = 0x24;
pub const HDR_ARENA: usize = 0x44;
pub const HDR_MATCH_NAME: usize = 0x84;
pub const HDR_DISPLAY_DATE: usize = 0xc4;
pub const HDR_SORT_DATE: usize = 0xe4;
pub const HDR_VERSION: usize = 0x104;
pub const HDR_BUFFER_SIZE: usize = 0x124;

// ---- replay speed ----

/// `MKRecorder`: the current `EventRecorder*`; a `MatchInputPlayback` while a replay plays.
pub const RECORDER_PTR: u32 = 0x033c_88a8;
/// `??_7MatchInputPlayback` and its slot 3, `RecordFencepost(this, type, data, size)` —
/// called for every fencepost event of every replayed frame.
pub const PLAYBACK_VTABLE: u32 = 0x0261_d388;
pub const PLAYBACK_FENCEPOST_SLOT: u32 = PLAYBACK_VTABLE + 3 * 8;
pub const RECORD_FENCEPOST: u32 = 0x0039_1e30;
/// Fencepost event `TickCounter`.
pub const EVENT_TICK_COUNTER: u32 = 0x00ff_0004;
/// MatchInputPlayback::DisplayErrorDialog sets this on fencepost errors.
pub const PLAYBACK_ERROR: usize = 0x104;
/// `CurrentGGPOSlowdown` (f64 seconds): `HVS_FrameStall` waits that much longer for the frame.
pub const GGPO_SLOWDOWN: u32 = 0x0321_3698;
/// `GForwardSimulateCount` (u32): `FEngineLoop::Tick` runs N extra ticks next frame.
/// Not used for replay speed: those catch-up ticks desync replays (tested 2026-12-09);
/// a negative `CurrentGGPOSlowdown` speeds replays up without desync.
/// The game resets both every frame, so the effect lasts only while we keep writing.
pub const FORWARD_SIMULATE_COUNT: u32 = 0x0347_eca8;

// ---- main menu ----

/// `??_7UIMainMenuScreen` slot 16: `UIMainMenuScreen::StartScreen(this)` — the main menu
/// is shown (after the title screen and profile load, and after every return to it).
pub const MAIN_MENU_START_SLOT: u32 = 0x0268_d068 + 16 * 8;
pub const MAIN_MENU_START_SCREEN: u32 = 0x006f_c160;

// ---- menu input (physical devices only) ----

/// GAMEPAD::UpdateGamepadButtonStates → GAMEPAD::GetGamepadButtonStates.
/// Input::UpdateControllers calls this for the first eight (physical) slots.
pub const MENU_BUTTONS: CallSite = CallSite {
    at: 0x0098_041a,
    target: 0x0096_ff90,
};
/// The two controller implementations of InputDevice in this build.
/// KeyboardInputDevice uses the same logical switch map as these devices.
pub const XINPUT_DEVICE_VTABLE: usize = 0x026f_b4d8;
pub const DINPUT_DEVICE_VTABLE: usize = 0x026f_b758;
/// UIScreenController::RunController → UIController::CheckButtonHandlers.
pub const CHECK_MENU_BUTTONS: CallSite = CallSite {
    at: 0x006e_a4f3,
    target: 0x006d_12c0,
};
/// Lobby screen vtable and the two handlers registered for Back.
pub const CHAT_SCREEN: usize = 0x0262_5718;
pub const LEAVE_ROOM: usize = 0x003c_6a90;
pub const LEAVE_ROOMS: usize = 0x003c_d570;
/// Script input adapter → Input::CheckAndEatSwitchEdge.
pub const SCRIPT_BUTTON: CallSite = CallSite {
    at: 0x0009_59f1,
    target: 0x0096_98b0,
};
pub const ACTIVE_VM: usize = 0x033c_8888;
pub const VM_FUNCTION: usize = 0x1488;
pub const FUNCTION_NAME_HASH: usize = 0x28;
/// Input::m_Gamepads[12]. The last four are virtual, never route them to the UI.
pub const GAMEPADS: u32 = 0x033a_3750;
pub const GAMEPAD_SIZE: usize = 0x2e8;
/// GPCInput → PCInput.mIsSteamOverlayActive, read-only.
pub const PC_INPUT: u32 = 0x0339_e7c0;
pub const STEAM_OVERLAY_ACTIVE: usize = 0x40;

/// RunSubMission → SubMissionGenericRoundFinish, before the round counter advances.
pub const ROUND_FINISH: CallSite = CallSite {
    at: 0x0049_9074,
    target: 0x0049_fda0,
};
/// HasQuitalityStarted reads bit 40 of the flags at +8. This is set by
/// QuitalityBeginChores, not by a pending request or a regular Brutality.
pub const FGI_FINISH_FLAGS: usize = 0x08;
pub const QUITALITY_STARTED: u64 = 1 << 40;
pub const FGI_ROUND_NUMBER: usize = 0x1978;
pub const FGI_ROUND_WINNER: usize = 0x1980;
pub const FGI_ROUND_CONDITION: usize = 0x19e0;
pub const PLAYER_NUM_WINS: usize = 0x2bc;
/// GProgressionData.MatchRecordingData.mTemporaryRecordingSlots.
pub const TEMP_RECORDINGS: u32 = 0x032f_ecd0;
pub const TEMP_SLOT_COUNT: usize = 10;
pub const HDR_MODE: usize = 0x64;

/// FD3D11RHI::SwapBuffers → FD3D11Viewport::Present (main viewport).
#[cfg(feature = "replay-hud")]
pub const VIEWPORT_PRESENT: CallSite = CallSite {
    at: 0x0104_aec7,
    target: 0x0103_cea0,
};
/// Borrowed IDXGISwapChain inside FD3D11Viewport.
#[cfg(feature = "replay-hud")]
pub const VIEWPORT_CHAIN: usize = 0x40;

/// FightHUD_SetPlayerName → UIFightHUD::SetPlayerName. The caller has
/// validated the HUD handle and supplied the localized variation.
pub const HUD_SET_PLAYER_NAME: CallSite = CallSite {
    at: 0x0047_eca1,
    target: 0x0051_c3e0,
};

/// Replay controls (playing, display information).
pub const PLAYBACK_RUNNING: usize = 0x030d_55d0;
pub const PLAYBACK_PAUSED: usize = 0x030d_55d4;
pub const PLAYBACK_INFO: usize = 0x030d_55d8;
/// GAME_INFO flags applied at the beginning of the engine tick.
pub const PAUSE_FLAGS: usize = 0x14;
pub const PAUSE_REQUESTS: usize = 0x18;
/// FG_GAME_INFO.mGameState. Values from FG_GAME_INFO::GetGameStateString.
pub const FGI_GAME_STATE: usize = 0x1988;
/// FG_GAME_INFO::IsDemoFight reads bit 0 from GGameInfo.
pub const GAME_INFO_DEMO_FLAGS: usize = 0xc8;
pub const GS_INIT: u32 = 0;
pub const GS_LOADING_FIGHT: u32 = 1;
pub const GS_ATTRACT: u32 = 2;
pub const GS_MAINMENU: u32 = 3;
pub const GS_ONLINE: u32 = 4;
pub const GS_PROFILES: u32 = 6;
pub const GS_PSELECT: u32 = 7;
pub const GS_PLAY: u32 = 8;
pub const GS_LADDER: u32 = 12;
/// PlaybackControls uses RequestGamePause with mask 2 on this build.
pub const REQUEST_GAME_PAUSE: usize = 0x0049_7a90;
pub const REQUEST_GAME_PAUSE_SLOT: usize = 0xc8;
/// Practice settings are zero for visible, including the damage option.
pub const PRACTICE_DAMAGE: usize = 0x0331_bcee;
pub const PRACTICE_HUD: usize = 0x0331_bcf3;
pub const FGI_TICK: usize = 0xd0;
/// GetFGCharacterObj(PLAYER_NUM) and its current fighter state.
pub const GET_FIGHTER: usize = 0x005b_bf60;
pub const FIGHTER_STATE: usize = 0xa2c;
/// FGCharacterObj::SetState saves the old state on every transition.
pub const FIGHTER_PREVIOUS_STATE: usize = 0xa30;
/// Live animation and reaction VMProc objects, and VMProc::mFunction.
pub const FIGHTER_PROCS: [usize; 2] = [0x17e0, 0x1830];
pub const PROC_FUNCTION: usize = 0x140;
/// PracticeScreenInterface::AddDamageText(BLOCK_REQ, FGCharacterObj*, const char*).
pub const ADD_DAMAGE_TEXT: usize = 0x006c_ea50;
/// PracticeScreenInterface's current screen handle and next floating text slot.
pub const PRACTICE_SCREEN: usize = 0x0334_40e8;
pub const NEXT_DAMAGE_SLOT: usize = 0x0334_36b8;
/// MKItemNoDestroy::CheckObj<UIPracticeHUDScreen> and UIPracticeHUDScreen::TriggerDamage.
pub const CHECK_PRACTICE_SCREEN: usize = 0x006b_0660;
pub const TRIGGER_DAMAGE: usize = 0x0070_04f0;
/// FGCharacterObj::GetAICharacterSensoryInfo and AICharacterSensoryInfo::GetAIAttackProps.
pub const FIGHTER_SENSORY: usize = 0x001d_7520;
/// AICharacterSensoryInfo move and collision history.
pub const LAST_MOVE_HASH: usize = 0x10c;
pub const LAST_RECEIVED_ATTACK: usize = 0x15c;
pub const ATTACK_PROPS: usize = 0x0038_7710;
/// UIPracticeHUDScreen::SetDamageText copies the supplied UTF-16 text.
pub const SET_DAMAGE_TEXT: usize = 0x006e_c650;
pub const SET_HIT_TEXT: usize = 0x006e_d320;
pub const GET_HIT_MESSAGE: usize = 0x006d_8640;
/// UI-only combo display and its deferred Scaleform job.
pub const GET_FIGHT_HUD: usize = 0x0048_3b80;
pub const SET_COMBO_HITS: usize = 0x0051_86a0;
pub const COMBO_DRAW_SLOT: u32 = 0x0265_1d48;
pub const COMBO_DRAW: u32 = 0x0053_4630;
pub const ELEMENT_TEXT: usize = 0x002a_4240;
pub const ELEMENT_FRAME: usize = 0x002a_3f40;
pub const ELEMENT_PLAY: usize = 0x002a_3e60;
pub const CHECK_ELEMENT: usize = 0x0023_1d80;
pub const STATIC_TEXT: usize = 0x00c3_1ac0;
pub const MK_STRING: usize = 0x00c2_a980;

/// PRACTICE_INFO::ResetMatch -> ResetPracticeHUD after both players moved.
pub const PRACTICE_RESET: CallSite = CallSite {
    at: 0x0058_f2d0,
    target: 0x0058_f5f0,
};

/// ReactionInfo::ApplyDamage -> FG_GAME_INFO::NotifyOnHitListeners.
pub const NOTIFY_HIT: CallSite = CallSite {
    at: 0x001b_c733,
    target: 0x0049_2490,
};
/// ReactionInfo::GetAttackerObj validates the object's handle and generation.
pub const REACTION_ATTACKER: usize = 0x000f_6870;

/// DisplayDamage -> PracticeScreenInterface::AddDamageText.
pub const DAMAGE_POPUP: CallSite = CallSite {
    at: 0x0057_e650,
    target: ADD_DAMAGE_TEXT as u32,
};
/// UIPracticeHUDScreen::SetDamageText's deferred Scaleform callback.
pub const DAMAGE_TEXT_SLOT: u32 = 0x0268_e8d8;
pub const DAMAGE_TEXT_DRAW: u32 = 0x0070_2970;
pub const CHECK_TEXT_ITEM: usize = 0x0028_6610;
pub const AS3_VALUE_INTERFACE: usize = 0x029f_3170;
pub const TEXT_FIELD_VTABLE: usize = 0x029b_3aa0;
/// Scaleform TextField::SetBackgroundColor(const Color&) and DocView::SetViewRect.
pub const TEXT_BACKGROUND: usize = 0x01db_5a90;
pub const TEXT_VIEW_RECT: usize = 0x01db_8500;
pub const TEXT_WIDTH: usize = 0x01df_20a0;
