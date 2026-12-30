//! One native Open dialog for files and folders. The folder button acts on
//! the open directory, independently of any highlighted files.
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows::Win32::Foundation::{E_INVALIDARG, E_POINTER, ERROR_CANCELLED, S_OK};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::{
    CDCS_ENABLEDVISIBLE, CDCS_VISIBLE, Common::COMDLG_FILTERSPEC, FDE_OVERWRITE_RESPONSE,
    FDE_SHAREVIOLATION_RESPONSE, FDEOR_DEFAULT, FDESVR_DEFAULT, FOS_ALLOWMULTISELECT,
    FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
    FOS_PATHMUSTEXIST, FileOpenDialog, IFileDialog, IFileDialogControlEvents,
    IFileDialogControlEvents_Impl, IFileDialogCustomize, IFileDialogEvents, IFileDialogEvents_Impl,
    IFileOpenDialog, IShellItem, SIGDN_FILESYSPATH,
};
use windows_core::{BOOL, ComObject, Interface, Ref, Result, implement, w};

const USE_FOLDER: u32 = 1001;

fn filesystem_path(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: the item is live and returns a COM-owned, terminated UTF-16
    // string. Copy its code units before freeing the allocation exactly once.
    let path = unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        if name.is_null() {
            return Err(E_POINTER.into());
        }
        let path = OsString::from_wide(name.as_wide());
        CoTaskMemFree(Some(name.as_ptr().cast()));
        PathBuf::from(path)
    };
    if !path.is_absolute() {
        return Err(E_INVALIDARG.into());
    }
    Ok(path)
}

fn current_folder(dialog: &IFileDialog) -> Result<PathBuf> {
    // SAFETY: called from the dialog's own events while it is open.
    let item = unsafe { dialog.GetFolder()? };
    let path = filesystem_path(&item)?;
    // Explorer can also navigate into a ZIP as if it were a folder.
    if !path.is_dir() {
        return Err(E_INVALIDARG.into());
    }
    Ok(path)
}

// Advise requires IFileDialogEvents. The dialog queries this same object
// for IFileDialogControlEvents to dispatch the custom button.
#[implement(IFileDialogEvents, IFileDialogControlEvents)]
struct FolderButton {
    chosen: OnceLock<PathBuf>,
}

impl IFileDialogControlEvents_Impl for FolderButton_Impl {
    fn OnButtonClicked(&self, controls: Ref<IFileDialogCustomize>, id: u32) -> Result<()> {
        if id == USE_FOLDER {
            let dialog: IFileDialog = controls.ok()?.cast()?;
            let folder = current_folder(&dialog)?;
            // SAFETY: this callback owns a reference to the open dialog.
            // Close does not produce file results, so keep our own selection.
            unsafe { dialog.Close(S_OK)? };
            let _ = self.chosen.set(folder);
        }
        Ok(())
    }

    fn OnItemSelected(&self, _: Ref<IFileDialogCustomize>, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn OnCheckButtonToggled(&self, _: Ref<IFileDialogCustomize>, _: u32, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn OnControlActivating(&self, _: Ref<IFileDialogCustomize>, _: u32) -> Result<()> {
        Ok(())
    }
}

impl IFileDialogEvents_Impl for FolderButton_Impl {
    fn OnFolderChange(&self, dialog: Ref<IFileDialog>) -> Result<()> {
        let dialog = dialog.ok()?;
        let controls: IFileDialogCustomize = dialog.cast()?;
        let state = if current_folder(dialog).is_ok() {
            CDCS_ENABLEDVISIBLE
        } else {
            CDCS_VISIBLE
        };
        // SAFETY: the button was added before registering this handler.
        unsafe { controls.SetControlState(USE_FOLDER, state) }
    }

    fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnOverwrite(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}

fn create(english: bool) -> Result<IFileOpenDialog> {
    let filters = [
        COMDLG_FILTERSPEC {
            pszName: if english {
                w!("MKX files")
            } else {
                w!("Файлы для MKX")
            },
            pszSpec: w!(
                "*.zip;*.xxx;*.xxx.xdelta;*.asi;*.ini;*.dll;*.mko;*.tfc;*.module;*.tweak;mkxmod.json"
            ),
        },
        COMDLG_FILTERSPEC {
            pszName: w!("ZIP"),
            pszSpec: w!("*.zip"),
        },
        COMDLG_FILTERSPEC {
            pszName: if english {
                w!("Game assets")
            } else {
                w!("Ресурсы игры")
            },
            pszSpec: w!("*.xxx;*.xxx.xdelta;*.mko;*.tfc;*.module;*.tweak"),
        },
        COMDLG_FILTERSPEC {
            pszName: if english {
                w!("Plugins and settings")
            } else {
                w!("Плагины и настройки")
            },
            pszSpec: w!("*.asi;*.ini;*.dll"),
        },
        COMDLG_FILTERSPEC {
            pszName: w!("mkxmod.json"),
            pszSpec: w!("mkxmod.json"),
        },
    ];
    // SAFETY: the calling UI thread owns an STA. All strings are static
    // and the filter slice lives through SetFileTypes.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_ALLOWMULTISELECT
                | FOS_FORCEFILESYSTEM
                | FOS_FILEMUSTEXIST
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetFileTypes(&filters)?;
        dialog.SetTitle(if english {
            w!("Select files or open a folder to add to the library")
        } else {
            w!("Выберите файлы или откройте папку для добавления в библиотеку")
        })?;
        let controls: IFileDialogCustomize = dialog.cast()?;
        controls.AddPushButton(
            USE_FOLDER,
            if english {
                w!("Select current folder")
            } else {
                w!("Выбрать текущую папку")
            },
        )?;
        Ok(dialog)
    }
}

pub(super) fn pick(english: bool) -> io::Result<Option<Vec<PathBuf>>> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balance this thread's successful initialization, including S_FALSE.
            unsafe { CoUninitialize() };
        }
    }

    // SAFETY: the reserved argument is null. The guard outlives every COM reference.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
    let _apartment = Apartment;
    let dialog = create(english)?;
    let events = ComObject::new(FolderButton {
        chosen: OnceLock::new(),
    });
    // SAFETY: the owner is the active window of the calling thread or null.
    // Keep the sink alive through Show, then detach it on every outcome.
    let shown = unsafe {
        let cookie = dialog.Advise(&events.to_interface::<IFileDialogEvents>())?;
        let shown = dialog.Show(Some(GetActiveWindow()));
        dialog.Unadvise(cookie)?;
        shown
    };
    if let Err(error) = shown {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(None);
        }
        return Err(error.into());
    }
    if let Some(folder) = events.chosen.get() {
        return Ok(Some(vec![folder.clone()]));
    }
    // SAFETY: normal Open succeeded and each index is within the returned array.
    unsafe {
        let files = dialog.GetResults()?;
        let mut paths = Vec::new();
        for i in 0..files.GetCount()? {
            paths.push(filesystem_path(&files.GetItemAt(i)?)?);
        }
        Ok((!paths.is_empty()).then_some(paths))
    }
}
