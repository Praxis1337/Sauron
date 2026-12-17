//! Face unlock in the app: cancelling the model download, and the picture
//! "Was this you?" shows.

use super::*;

#[test]
fn the_model_download_can_be_cancelled() {
    let (mut app, home) = calm_app("face-cancel");
    let _ = app.update(Msg::FaceSetup);
    let _ = app.update(Msg::SetupNext);
    assert!(matches!(app.modal, Some(Modal::FaceSetup(Setup::Download))) && app.busy);
    // Cancel works while it downloads: the setup closes at once.
    let _ = app.view();
    let _ = app.update(Msg::CancelFaceDownload);
    assert!(app.modal.is_none());
    // Busy until the download has really stopped, so another can't start
    // over the same file; then nothing is shown about the cancel.
    let _ = app.update(Msg::FaceSetup);
    assert!(app.modal.is_none());
    let _ = app.update(Msg::ModelsReady(
        Err(sauron::face::models::CANCELLED.into()),
    ));
    assert!(!app.busy && app.modal.is_none() && app.error.is_empty());
    // Elsewhere it does nothing.
    app.open(Modal::FaceSettings);
    let _ = app.update(Msg::CancelFaceDownload);
    assert!(matches!(app.modal, Some(Modal::FaceSettings)));
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_picture_goes_with_the_question() {
    let (mut app, home) = calm_app("face-picture");
    // A picture left from a question that is no longer open is dropped on
    // the next tick.
    app.look_picture = Some(iced::widget::image::Handle::from_rgba(
        1,
        1,
        vec![9, 9, 9, 255],
    ));
    app.open(Modal::LearnLook);
    let _ = app.view();
    app.next();
    let _ = app.update(Msg::Tick);
    assert!(app.look_picture.is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_picture_shown_is_the_one_wiped_not_a_copy() {
    // "Was this you?" shows the camera's picture itself: a copy made for
    // iced would be freed without being wiped.
    let shot = sauron::face::preview::Preview {
        size: 1,
        rgba: vec![9, 9, 9, 255],
    };
    let at = shot.rgba.as_ptr();
    let iced::widget::image::Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = super::super::face_phone::shown(shot)
    else {
        panic!("an RGBA picture");
    };
    assert_eq!((width, height), (1, 1));
    assert_eq!(pixels.as_ptr(), at);
    assert_eq!(&pixels[..], [9, 9, 9, 255]);
}
