//! Phone passkey unlock: pairing, use, removal.

use super::super::{off_runtime_result, App, Guide, Modal, Msg, PhoneFill, PhoneStep, UnlockHow};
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
                    self.open(Modal::PhoneSetup(PhoneStep::Security));
                }
            }
            Msg::PhoneStepNext => {
                if !self.busy {
                    if let Some(Modal::PhoneSetup(step)) = self.modal {
                        let next = match step {
                            PhoneStep::Security => PhoneStep::HowItWorks,
                            PhoneStep::HowItWorks => PhoneStep::Password,
                            PhoneStep::Password | PhoneStep::Done => step,
                        };
                        if next != step {
                            self.error.clear();
                            self.modal = Some(Modal::PhoneSetup(next));
                        }
                    }
                }
            }
            Msg::PhoneStepBack => {
                if !self.busy {
                    if let Some(Modal::PhoneSetup(step)) = self.modal {
                        let prev = match step {
                            PhoneStep::HowItWorks => PhoneStep::Security,
                            PhoneStep::Password => PhoneStep::HowItWorks,
                            PhoneStep::Security | PhoneStep::Done => step,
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
                let Some(run) = self.phone.as_mut().filter(|r| r.id == id) else {
                    return Task::none();
                };
                use sauron::phone::{Event, Stage};
                match event {
                    Event::Qr(text) => {
                        run.qr = sauron::phone::qr_modules(&text);
                        if run.stage == Stage::Preparing {
                            run.stage = Stage::Qr;
                        }
                    }
                    Event::Stage(stage) => run.stage = stage,
                    Event::Status(words) => run.status = words,
                    Event::Paired(result) => {
                        let salt = run.salt;
                        self.phone = None;
                        let paired = match result {
                            Ok(paired) => paired,
                            Err(e) => {
                                self.error = e;
                                return Task::none();
                            }
                        };
                        // Saved with the password typed before pairing,
                        // checked against every folder.
                        self.busy = true;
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
                    Event::Secret(result) => {
                        let fill = run.fill;
                        self.phone = None;
                        let password =
                            result.and_then(|secret| vault::phone::password(&self.p, &secret));
                        match (password, fill) {
                            (Ok(password), Some(PhoneFill::Current)) => {
                                self.current_password = password;
                                self.log("phone_used", "Your phone gave the folder password.");
                            }
                            // That sheet has several buttons for it: which
                            // one is the person's choice.
                            (Ok(password), _)
                                if matches!(self.modal, Some(Modal::FaceSettings)) =>
                            {
                                self.pass = password;
                                self.log("phone_used", "Your phone gave the folder password.");
                            }
                            (Ok(password), _) => {
                                if matches!(self.modal, Some(Modal::Pass(Mode::Encrypt))) {
                                    self.again.zeroize();
                                    *self.again = (*password).clone();
                                }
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
                match result.and_then(|()| vault::phone::new_salt()) {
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
            Msg::PhoneSaved(result) => {
                self.busy = false;
                self.phone_enrolled = vault::phone::enrolled(&self.p);
                match result {
                    Ok(()) => {
                        let note = "Phone unlock is on: approve on your phone instead of typing your folder password.".to_string();
                        self.log("phone_unlock", &note);
                        self.notice = note;
                        self.pass.zeroize();
                        self.error.clear();
                        self.opened = Instant::now();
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
}
