/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

#[cfg(any(feature = "gui", feature = "core"))]
pub mod authorize;
pub mod protocol;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod runtime;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod server;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod session;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod session_registry;
pub mod session_role;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod socket;
#[cfg(any(feature = "gui", feature = "core"))]
pub mod update_router;
