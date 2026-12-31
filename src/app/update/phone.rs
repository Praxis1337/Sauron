//! Phone passkey unlock: pairing, use, removal.

use super::super::view::ask::Pairing;
use super::super::{off_runtime_result, App, Guide, Modal, Msg, PhoneFill, PhoneStep, UnlockHow};
use super::PASS_FIELD;
use iced::Task;
use sauron::vault::{self, Mode};
use std::time::Instant;
use zeroize::Zeroize;

impl App {
    pub(super) fn handle_phone(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::QuickPhone => {
                if !self.busy {
                    if self.phone_enrolled {
                        self.open(Modal::Pass(Mode::Decrypt));
                        return self.update(Msg::PhoneUse(PhoneFill::Pass));
                    }
                    return self.update(Msg::PhoneSetup);
                }
            }
            Msg::PhoneSetup => {
                if !self.busy {
                    self.open(Modal::PhoneSetup(PhoneStep::Start));
                }
            }
            Msg::PhoneStepNext => {
                if !self.busy {
                    if let Some(Modal::PhoneSetup(step)) = self.modal {
                        let next = match step {
                            PhoneStep::Start => PhoneStep::Password,
                            PhoneStep::Password | PhoneStep::Done => step,
                        };
                        if next != step {
                            self.error.clear();
                            self.modal = Some(Modal::PhoneSetup(next));
                            return iced::widget::operation::focus(PASS_FIELD);
                        }
                    }
                }
            }
            Msg::PhoneStepBack => {
                if !self.busy {
                    if let Some(Modal::PhoneSetup(step)) = self.modal {
                        let prev = match step {
                            PhoneStep::Password => PhoneStep::Start,
                            PhoneStep::Start | PhoneStep::Done => step,
                        };
                        if prev != step {
                            self.error.clear();
                            self.modal = Some(Modal::PhoneSetup(prev));
                        }
                    }
                }
            }
            Msg::PhoneRemove => {
                if !self.busy {
                    self.open(Modal::PhoneForget);
                }
            }
            Msg::PhoneCancel => self.phone = None,
            Msg::PhoneAgain => {
                // Not in the middle of something else: a browser locking.
                if self.busy {
                    return Task::none();
                }
                let Some(run) = self.phone.take_if(|run| run.failed.is_some()) else {
                    return Task::none();
                };
                match run.fill {
                    Some(fill) => return self.update(Msg::PhoneUse(fill)),
                    // The password typed before was right.
                    None => self.pair_phone(),
                }
            }
            Msg::PhoneUse(fill) => {
                if self.busy || self.phone.is_some() {
                    return Task::none();
                }
                // Another way in: a face check that failed is over.
                self.halo = None;
                match vault::phone::request(&self.p) {
                    Ok((credential, salt)) => {
                        self.error.clear();
                        self.start_phone(
                            sauron::phone::Job::Secret { credential, salt },
                            Some(fill),
                            salt,
                        );
                    }
                    Err(e) => self.error = e,
                }
            }
            Msg::PhoneEvent(id, event) => {
                let run = self.phone.as_mut().filter(|r| r.id == id);
                let Some(run) = run.filter(|r| r.failed.is_none()) else {
                    return Task::none();
                };
                use sauron::phone::{Event, Stage};
                match event {
                    Event::Qr(text) => {
                        run.qr = sauron::phone::qr_modules(&text);
                        run.codes += 1;
                        if run.stage == Stage::Preparing {
                            run.stage = Stage::Qr;
                        }
                    }
                    Event::Stage(stage) => {
                        if run.stage != stage {
                            run.stage_at = Instant::now();
                        }
                        run.stage = stage;
                    }
                    // It says why, and can ask again.
                    Event::Paired(Err(why)) | Event::Secret(Err(why)) => run.failed = Some(why),
                    Event::Paired(Ok(paired)) => {
                        let salt = run.salt;
                        self.phone = None;
                        // Saved with the password typed before pairing,
                        // checked against every folder.
                        self.busy = true;
                        self.ask.pairing = Some(Pairing::Sealing);
                        let pass = std::mem::take(&mut self.pass);
                        let paths = self.p.clone();
                        return Task::perform(
                            off_runtime_result("phone setup", move || {
                                vault::phone::set_up(
                                    &paths,
                                    &pass,
                                    &paired.credential,
                                    salt,
                                    &paired.secret,
                                )
                            }),
                            Msg::PhoneSaved,
                        );
                    }
                    Event::Secret(Ok(secret)) => {
                        let fill = run.fill;
                        self.phone = None;
                        let password = vault::phone::password(&self.p, &secret);
                        match (password, fill) {
                            // Changing the password, the face unlock settings
                            // and whatever deletes for good: the phone only
                            // fills it in, and the button is still theirs.
                            (Ok(password), fill) if !self.phone_may_answer() => {
                                if fill == Some(PhoneFill::Current) {
                                    self.current_password = password;
                                } else {
                                    self.pass = password;
                                }
                                self.log("phone_used", "Your phone gave the folder password.");
                            }
                            // Something else began meanwhile (a browser
                            // locking): it's filled in, to send after.
                            (Ok(password), _) if self.busy => {
                                self.pass = password;
                                self.log("phone_used", "Your phone gave the folder password.");
                            }
                            (Ok(password), _) => {
                                if matches!(self.modal, Some(Modal::Pass(m)) if m.decrypting()) {
                                    self.unlock_pending_how = Some(UnlockHow::Phone);
                                }
                                self.pass = password;
                                self.log("phone_used", "Your phone gave the folder password.");
                                // As if typed and submitted.
                                let submit = if matches!(
                                    self.modal,
                                    Some(Modal::BrowserSetup(Guide::Password))
                                ) {
                                    Msg::GuideNext
                                } else {
                                    Msg::Confirm
                                };
                                return self.update(submit);
                            }
                            (Err(e), _) => self.error = e,
                        }
                    }
                }
            }
            Msg::PhonePassChecked(result) => {
                self.busy = false;
                if !matches!(self.modal, Some(Modal::PhoneSetup(PhoneStep::Password))) {
                    return Task::none();
                }
                self.ask.pairing = None;
                match result {
                    Ok(()) => self.pair_phone(),
                    Err(e) => {
                        self.pass.zeroize();
                        self.error = e;
                    }
                }
            }
            Msg::PhoneSaved(result) => {
                self.busy = false;
                self.ask.pairing = None;
                self.phone_enrolled = vault::phone::enrolled(&self.p);
                match result {
                    Ok(()) => {
                        let note = "Phone unlock is on: approve on your phone instead of typing your folder password.".to_string();
                        self.log("phone_unlock", &note);
                        self.notice = note;
                        self.pass.zeroize();
                        self.error.clear();
                        self.modal = Some(Modal::PhoneSetup(PhoneStep::Done));
                    }
                    Err(e) => {
                        self.error = format!(
                            "{e} Delete the new Sauron passkey from your phone, then try again."
                        );
                    }
                }
            }
            Msg::PhoneForgotten(result) => {
                self.busy = false;
                self.phone_enrolled = vault::phone::enrolled(&self.p);
                match result {
                    Ok(()) => {
                        let note = "Phone unlock is off. Also delete the Sauron passkey from your phone's passwords.".to_string();
                        self.log("phone_unlock", &note);
                        self.notice = note;
                        self.next();
                    }
                    Err(e) => self.error = e,
                }
            }
            _ => unreachable!(),
        }
        Task::none()
    }

    /// Show the phone a code to pair with. The password typed is right.
    fn pair_phone(&mut self) {
        match vault::phone::new_salt() {
            Ok(salt) => {
                let user = self.user_name.clone();
                self.start_phone(sauron::phone::Job::Pair { salt, user }, None, salt);
            }
            Err(e) => {
                self.pass.zeroize();
                self.error = e;
            }
        }
    }
}
