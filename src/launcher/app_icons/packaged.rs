use crate::scenes::bindings::{exe_paths_equal, executable_matches, WindowsAppsExecutable};
use std::path::Path;
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows::Win32::Storage::Packaging::Appx::{
    AppxFactory, GetPackagePathByFullName, GetPackagesByPackageFamily, IAppxFactory,
    PackageFamilyNameFromFullName, PACKAGE_FAMILY_NAME_MAX_LENGTH,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;

pub(super) struct InstalledApp {
    pub(super) exe: String,
    pub(super) aumid: Option<String>,
}

/// Resolve the registered version for this user, then identify the manifest entry by executable.
pub(super) unsafe fn installed_app(
    path: &str,
    binding: WindowsAppsExecutable<'_>,
) -> Option<InstalledApp> {
    let mut family = [0; PACKAGE_FAMILY_NAME_MAX_LENGTH as usize + 1];
    let mut family_length = family.len() as u32;
    if PackageFamilyNameFromFullName(
        &HSTRING::from(binding.package_full_name),
        &mut family_length,
        Some(PWSTR(family.as_mut_ptr())),
    ) != ERROR_SUCCESS
    {
        return None;
    }

    let family = PWSTR(family.as_mut_ptr());
    let mut count = 0;
    let mut length = 0;
    if GetPackagesByPackageFamily(family, &mut count, None, &mut length, None)
        != ERROR_INSUFFICIENT_BUFFER
        || count == 0
        || length == 0
    {
        return None;
    }
    let mut names = vec![PWSTR::null(); count as usize];
    let mut buffer = vec![0; length as usize];
    if GetPackagesByPackageFamily(
        family,
        &mut count,
        Some(names.as_mut_ptr()),
        &mut length,
        Some(PWSTR(buffer.as_mut_ptr())),
    ) != ERROR_SUCCESS
    {
        return None;
    }

    let mut candidates = names[..count as usize].iter().filter_map(|&full_name| {
        let root = package_install_path(full_name)?;
        let exe = Path::new(&root)
            .join(binding.relative_exe)
            .into_os_string()
            .into_string()
            .ok()?;
        executable_matches(path, &exe).then_some((root, exe))
    });
    let (root, exe) = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    Some(InstalledApp {
        exe,
        aumid: manifest_aumid(Path::new(&root), binding.relative_exe),
    })
}

unsafe fn package_install_path(full_name: PWSTR) -> Option<String> {
    let mut length = 0;
    if GetPackagePathByFullName(full_name, &mut length, None) != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut path = vec![0; length as usize];
    let path_ptr = PWSTR(path.as_mut_ptr());
    (GetPackagePathByFullName(full_name, &mut length, Some(path_ptr)) == ERROR_SUCCESS)
        .then(|| path_ptr.to_string().ok())
        .flatten()
}

unsafe fn manifest_aumid(root: &Path, relative_exe: &str) -> Option<String> {
    let factory: IAppxFactory = CoCreateInstance(&AppxFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let file = HSTRING::from(root.join("AppxManifest.xml").as_os_str());
    let stream = SHCreateStreamOnFileEx(&file, STGM_READ.0, 0, false, None).ok()?;
    let manifest = factory.CreateManifestReader(&stream).ok()?;
    let apps = manifest.GetApplications().ok()?;
    let mut aumid = None;
    while apps.GetHasCurrent().ok()?.as_bool() {
        let app = apps.GetCurrent().ok()?;
        if app
            .GetStringValue(w!("Executable"))
            .ok()
            .and_then(task_string)
            .is_some_and(|exe| exe_paths_equal(&exe, relative_exe))
        {
            if aumid.is_some() {
                return None;
            }
            aumid = Some(task_string(app.GetAppUserModelId().ok()?)?);
        }
        let _ = apps.MoveNext().ok()?;
    }
    aumid
}

fn task_string(value: PWSTR) -> Option<String> {
    if value.is_null() {
        return None;
    }
    unsafe {
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        text.filter(|text| !text.is_empty())
    }
}
