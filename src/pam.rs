// SPDX-License-Identifier: MIT
//! Direct libpam authentication.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

const PAM_SUCCESS: c_int = 0;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_BUF_ERR: c_int = 5;
const PAM_AUTH_ERR: c_int = 7;
const PAM_MAXTRIES: c_int = 11;
const PAM_NEW_AUTHTOK_REQD: c_int = 12;
const PAM_CONV_ERR: c_int = 19;

/// Outcome of one PAM authentication conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PamOutcome {
    /// `pam_authenticate` and `pam_acct_mgmt` both succeeded.
    Success,
    /// The credentials were rejected (`PAM_AUTH_ERR` / `PAM_MAXTRIES`).
    Failed,
    /// Anything else, with a bounded human-readable message.
    Error(String),
}

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

#[repr(C)]
struct PamConversation {
    conv: Option<
        unsafe extern "C" fn(
            c_int,
            *mut *const PamMessage,
            *mut *mut PamResponse,
            *mut c_void,
        ) -> c_int,
    >,
    appdata_ptr: *mut c_void,
}

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conversation: *const PamConversation,
        handle: *mut *mut PamHandle,
    ) -> c_int;
    fn pam_authenticate(handle: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(handle: *mut PamHandle, status: c_int) -> c_int;
    fn pam_strerror(handle: *mut PamHandle, status: c_int) -> *const c_char;
}

struct Answers {
    username: CString,
    password: CString,
}

unsafe extern "C" fn conversation(
    count: c_int,
    messages: *mut *const PamMessage,
    responses: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if count <= 0 || messages.is_null() || responses.is_null() || appdata.is_null() {
        return PAM_CONV_ERR;
    }
    let answers = unsafe { &*(appdata.cast::<Answers>()) };
    let count = count as usize;
    let memory =
        unsafe { libc::calloc(count, std::mem::size_of::<PamResponse>()) } as *mut PamResponse;
    if memory.is_null() {
        return PAM_BUF_ERR;
    }
    for index in 0..count {
        let message = unsafe { *messages.add(index) };
        if message.is_null() {
            continue;
        }
        let answer = match unsafe { (*message).msg_style } {
            PAM_PROMPT_ECHO_OFF => Some(&answers.password),
            PAM_PROMPT_ECHO_ON => Some(&answers.username),
            PAM_ERROR_MSG | PAM_TEXT_INFO => None,
            _ => None,
        };
        if let Some(answer) = answer {
            let duplicate = unsafe { libc::strdup(answer.as_ptr()) };
            if duplicate.is_null() {
                for done in 0..index {
                    let response = unsafe { &mut *memory.add(done) };
                    if !response.resp.is_null() {
                        unsafe { libc::free(response.resp.cast()) };
                    }
                }
                unsafe { libc::free(memory.cast()) };
                return PAM_BUF_ERR;
            }
            unsafe {
                (*memory.add(index)).resp = duplicate;
            }
        }
    }
    unsafe {
        *responses = memory;
    }
    PAM_SUCCESS
}

fn error_text(handle: *mut PamHandle, status: c_int) -> String {
    let pointer = unsafe { pam_strerror(handle, status) };
    if pointer.is_null() {
        return format!("PAM error {status}");
    }
    let text = unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned();
    text.chars().take(200).collect()
}

/// Authenticates `password` for `username` through PAM service `service`
/// (callers pass `"login"` unless configured otherwise). Never panics on
/// bad input: NUL bytes or an empty service/user are rejected before any
/// PAM call. The password never appears in the returned message.
pub fn authenticate(service: &str, username: &str, password: &str) -> PamOutcome {
    if service.is_empty() || username.is_empty() {
        return PamOutcome::Error("Invalid PAM service or user name".into());
    }
    let user = match CString::new(username) {
        Ok(user) => user,
        Err(_) => return PamOutcome::Error("Invalid user name".into()),
    };
    let service = match CString::new(service) {
        Ok(service) => service,
        Err(_) => return PamOutcome::Error("Invalid PAM service".into()),
    };
    let password = match CString::new(password) {
        Ok(password) => password,
        Err(_) => return PamOutcome::Error("Password contains a NUL".into()),
    };
    let answers = Answers {
        username: user.clone(),
        password,
    };
    let conversation = PamConversation {
        conv: Some(conversation),
        appdata_ptr: (&answers as *const Answers).cast_mut().cast(),
    };
    let mut handle: *mut PamHandle = ptr::null_mut();
    let status = unsafe { pam_start(service.as_ptr(), user.as_ptr(), &conversation, &mut handle) };
    if status != PAM_SUCCESS {
        let message = error_text(handle, status);
        if !handle.is_null() {
            unsafe { pam_end(handle, status) };
        }
        return PamOutcome::Error(message);
    }
    let authenticated = unsafe { pam_authenticate(handle, 0) };
    if authenticated != PAM_SUCCESS {
        let outcome = if matches!(authenticated, PAM_AUTH_ERR | PAM_MAXTRIES) {
            PamOutcome::Failed
        } else {
            PamOutcome::Error(error_text(handle, authenticated))
        };
        unsafe { pam_end(handle, authenticated) };
        return outcome;
    }
    let account = unsafe { pam_acct_mgmt(handle, 0) };
    unsafe { pam_end(handle, account) };
    match account {
        PAM_SUCCESS => PamOutcome::Success,
        PAM_NEW_AUTHTOK_REQD => {
            PamOutcome::Error("Password expired — renew it from a terminal".into())
        }
        _ => PamOutcome::Error(format!("Account check failed ({account})")),
    }
}

/// Returns the effective user's account name via `getpwuid_r`, falling
/// back to `$USER`/`$LOGNAME` (a compositor started by a display manager
/// or service may not have `USER` set).
pub fn current_user() -> String {
    let uid = unsafe { libc::getuid() };
    let mut passwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buffer = [0 as libc::c_char; 4096];
    let mut result: *mut libc::passwd = ptr::null_mut();
    let status = unsafe {
        libc::getpwuid_r(
            uid,
            passwd.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut result,
        )
    };
    if status == 0 && !result.is_null() {
        let passwd = unsafe { passwd.assume_init() };
        if !passwd.pw_name.is_null() {
            let name = unsafe { CStr::from_ptr(passwd.pw_name) };
            if let Ok(name) = name.to_str() {
                if !name.is_empty() {
                    return name.to_owned();
                }
            }
        }
    }
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "root".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_inputs_without_calling_pam() {
        assert!(matches!(
            authenticate("login", "bad\0user", "x"),
            PamOutcome::Error(_)
        ));
        assert!(matches!(
            authenticate("login", "miles", "bad\0password"),
            PamOutcome::Error(_)
        ));
        assert!(matches!(
            authenticate("", "miles", "x"),
            PamOutcome::Error(_)
        ));
        assert!(matches!(
            authenticate("login", "", "x"),
            PamOutcome::Error(_)
        ));
    }

    #[test]
    fn current_user_is_non_empty() {
        assert!(!current_user().is_empty());
    }
}

#[cfg(test)]
mod real_auth {
    use super::*;

    #[test]
    #[ignore = "hits the real PAM stack with a wrong password"]
    fn wrong_password_is_rejected_by_real_pam() {
        let user = current_user();
        let outcome = authenticate("login", &user, "wrongpass-not-the-password");
        assert_eq!(outcome, PamOutcome::Failed, "user {user}");
    }
}
