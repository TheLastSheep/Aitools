use super::*;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboardItem, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSURL};

fn fixture(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let mut encoded = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(width, height)
        .write_to(&mut encoded, format)
        .unwrap();
    encoded.into_inner()
}

#[test]
fn spec_016_r2e_native_paste_validates_and_converts_images() {
    let tiff = fixture(10, 12, ImageFormat::Tiff);
    let data = image_data_url(&tiff, ImageFormat::Tiff).unwrap();
    assert!(data.starts_with("data:image/png;base64,"));
    let bytes = STANDARD.decode(data.split_once(',').unwrap().1).unwrap();
    assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 10);
    assert_eq!(image::load_from_memory(&bytes).unwrap().height(), 12);
    let excessive = fixture(4000, 2001, ImageFormat::Tiff);
    assert!(image_data_url(&excessive, ImageFormat::Tiff).is_err());
    assert!(image_data_url(&tiff, ImageFormat::Png).is_err());
    assert!(image_data_url(b"not an image", ImageFormat::Jpeg).is_err());
    let jpeg = fixture(3, 3, ImageFormat::Jpeg);
    assert_eq!(
        image_data_url(&jpeg, ImageFormat::Jpeg).unwrap(),
        format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg))
    );
}

#[test]
fn spec_016_r2e_native_paste_preserves_precedence_and_generation() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("copied.tiff");
    std::fs::write(&file, b"this file must not be decoded").unwrap();
    objc2::rc::autoreleasepool(|_| {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let (file_type, tiff_type) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypeTIFF) };
        let write = |file_url: bool| {
            let item = NSPasteboardItem::new();
            assert!(item.setData_forType(
                &NSData::with_bytes(&fixture(3, 4, ImageFormat::Tiff)),
                tiff_type
            ));
            if file_url {
                let url = NSURL::fileURLWithPath(&NSString::from_str(file.to_str().unwrap()));
                assert!(item.setString_forType(&url.absoluteString().unwrap(), file_type));
            }
            let item: Retained<ProtocolObject<dyn NSPasteboardWriting>> =
                ProtocolObject::from_retained(item);
            board.clearContents();
            assert!(board.writeObjects(&NSArray::from_retained_slice(&[item])));
            board.changeCount()
        };
        let old = write(true);
        assert!(
            matches!(read_selection(&board, old, true).unwrap(), Some(NativePasteSelection::Files(files)) if files.len() == 1 && files[0].path == file.to_str().unwrap())
        );
        let current = write(false);
        assert!(read_selection(&board, old, true).unwrap().is_none());
        assert!(read_selection(&board, current, false).unwrap().is_none());
        assert!(
            matches!(read_selection(&board, current, true).unwrap(), Some(NativePasteSelection::Image(data)) if data.starts_with("data:image/png;base64,"))
        );
        assert_eq!(board.changeCount(), current);
        board.clearContents();
    });
}

#[test]
fn spec_016_r2e_native_paste_preserves_mixed_file_order() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("素材 文件夹");
    let file = temp.path().join("Photo %.png");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(&file, b"the file itself must not be opened for image paste").unwrap();

    objc2::rc::autoreleasepool(|_| {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let (file_type, png_type) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypePNG) };
        let items =
            [&directory, &file].map(|path| {
                let item = NSPasteboardItem::new();
                let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str().unwrap()));
                assert!(item.setString_forType(&url.absoluteString().unwrap(), file_type));
                if path == &file {
                    assert!(
                        item.setData_forType(&NSData::with_bytes(b"invalid PNG preview"), png_type)
                    );
                }
                ProtocolObject::<dyn NSPasteboardWriting>::from_retained(item)
            });
        assert!(board.writeObjects(&NSArray::from_retained_slice(&items)));
        let generation = board.changeCount();
        for allow_image in [false, true] {
            let Some(NativePasteSelection::Files(entries)) =
                read_selection(&board, generation, allow_image).unwrap()
            else {
                panic!("expected ordered copied files");
            };
            assert_eq!(
                entries,
                [
                    CopiedFileEntry {
                        path: directory.to_str().unwrap().into(),
                        name: "素材 文件夹".into(),
                        is_file: false,
                        is_directory: true,
                    },
                    CopiedFileEntry {
                        path: file.to_str().unwrap().into(),
                        name: "Photo %.png".into(),
                        is_file: true,
                        is_directory: false,
                    },
                ]
            );
            assert_eq!(board.changeCount(), generation);
        }
        // Release test data from the named board only.
        board.clearContents();
    });
}
