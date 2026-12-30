//! Local PCI discovery and fixed Debian graphics packages. Never unload a live driver.
use std::{fs, io, path::Path, process::Command};

const NVIDIA_IDS: &str = "/usr/share/nvidia/nvidia.ids";
const CHECK: &str =
    include_str!("../../../distro/iso/config/includes.chroot/usr/local/sbin/senin-check-nvidia");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    Nvidia,
    Amd,
    Intel,
    Detector,
}

impl Driver {
    pub fn id(self) -> &'static str {
        match self {
            Self::Nvidia => "nvidia",
            Self::Amd => "amd",
            Self::Intel => "intel",
            Self::Detector => "nvidia-detect",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        [Self::Nvidia, Self::Amd, Self::Intel, Self::Detector]
            .into_iter()
            .find(|driver| driver.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA proprietary driver",
            Self::Amd => "AMD firmware and Mesa",
            Self::Intel => "Intel firmware and Mesa",
            Self::Detector => "NVIDIA detection tools",
        }
    }

    fn packages(self) -> &'static [&'static str] {
        match self {
            Self::Nvidia => &[
                "nvidia-driver",
                "nvidia-kernel-dkms",
                "nvidia-smi",
                "libvulkan1",
                "vulkan-tools",
                "nvidia-vulkan-icd",
            ],
            Self::Amd => &[
                "firmware-amd-graphics",
                "libgl1-mesa-dri",
                "libegl-mesa0",
                "libvulkan1",
                "vulkan-tools",
                "mesa-vulkan-drivers",
            ],
            Self::Intel => &[
                "firmware-intel-graphics",
                "libgl1-mesa-dri",
                "libegl-mesa0",
                "libvulkan1",
                "vulkan-tools",
                "mesa-vulkan-drivers",
            ],
            Self::Detector => &["nvidia-detect"],
        }
    }

    fn install_packages(self, multiarch: bool) -> Vec<&'static str> {
        let mut packages = self.packages().to_vec();
        if self == Self::Nvidia && multiarch {
            packages.extend(["nvidia-driver-libs:i386", "nvidia-vulkan-icd:i386"]);
        }
        packages
    }

    pub fn install(self) -> io::Result<()> {
        // The Terminal entry point can also be called directly. Recheck hardware
        // and boot conditions here, independently of the original UI selection.
        if !scan()?.iter().any(|card| card.install == Some(self)) {
            return Err(io::Error::other(
                "This driver is not currently recommended. Rescan in Settings.",
            ));
        }
        let multiarch = self == Self::Nvidia
            && Command::new("/usr/bin/dpkg")
                .arg("--print-foreign-architectures")
                .output()
                .is_ok_and(|out| {
                    out.status.success()
                        && String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .any(|arch| arch == "i386")
                });
        let packages = self.install_packages(multiarch);
        println!("Debian packages: {}", packages.join(" "));
        let headers = if self == Self::Nvidia {
            prerequisites(&kernels()?, has_headers)
        } else {
            Vec::new()
        };
        // Check the entire request without privileges before installing even
        // the build tools. A missing repository or a conflict must stop here.
        preflight(&headers, &packages)?;
        if self == Self::Nvidia {
            // Finish this transaction before DKMS runs. Installing the metapackage
            // can change /vmlinuz, so inspect it again before touching Nouveau.
            apt(&headers)?;
            for kernel in kernels()? {
                if !has_headers(&kernel) {
                    return Err(io::Error::other(format!(
                        "Missing headers for {kernel}. NVIDIA installation stopped."
                    )));
                }
            }
        }
        apt(&packages)?;
        if self == Self::Nvidia {
            let check = check_nvidia()?;
            if !check.status.success() {
                eprint!("{}", String::from_utf8_lossy(&check.stderr));
                return Err(io::Error::other(
                    "NVIDIA verification failed. Do not restart.",
                ));
            }
            print!("{}", String::from_utf8_lossy(&check.stdout));
            println!("Save your work, then restart to load the driver.");
        }
        Ok(())
    }
}

fn prerequisites(kernels: &[String], present: impl Fn(&str) -> bool) -> Vec<String> {
    let mut packages = vec!["build-essential".into(), "linux-headers-amd64".into()];
    for kernel in kernels {
        if !present(kernel) {
            packages.push(format!("linux-headers-{kernel}"));
        }
    }
    packages
}

fn preflight(headers: &[String], packages: &[&str]) -> io::Result<()> {
    let plan = Command::new("/usr/bin/apt-get")
        .args(["--simulate", "--no-remove", "install"])
        .args(headers)
        .args(packages)
        .output()?;
    if !plan.status.success() {
        eprint!(
            "{}{}",
            String::from_utf8_lossy(&plan.stdout),
            String::from_utf8_lossy(&plan.stderr)
        );
        return Err(io::Error::other(
            "Cannot install these packages together. Refresh the package lists and check the Debian mirror components."
        ));
    }
    Ok(())
}

fn apt(packages: &[impl AsRef<std::ffi::OsStr>]) -> io::Result<()> {
    let status = Command::new("/usr/bin/sudo")
        .args(["--", "/usr/bin/apt-get", "--no-remove", "install"])
        .args(packages)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(
            "APT did not complete. Check the messages above before restarting.",
        ));
    }
    Ok(())
}

fn kernels() -> io::Result<Vec<String>> {
    let running = fs::read_to_string("/proc/sys/kernel/osrelease")?;
    let image = fs::canonicalize("/vmlinuz")?;
    let default = image
        .to_str()
        .and_then(|path| path.strip_prefix("/boot/vmlinuz-"))
        .ok_or_else(|| io::Error::other("Cannot identify the default kernel."))?;
    let mut names = vec![running.trim().to_owned(), default.to_owned()];
    names.dedup();
    if !names
        .iter()
        .all(|n| crate::catalog::valid_id(&format!("linux-headers-{n}")) && !n.is_empty())
    {
        return Err(io::Error::other("Unrecognized kernel version."));
    }
    Ok(names)
}

fn has_headers(kernel: &str) -> bool {
    Path::new(&format!("/lib/modules/{kernel}/build/Makefile")).is_file()
}

fn check_nvidia() -> io::Result<std::process::Output> {
    // Use the ISO's read-only check on older desktops too. No user-supplied script.
    Command::new("/bin/sh").args(["-c", CHECK]).output()
}

fn secure_boot_disabled() -> bool {
    if !Path::new("/sys/firmware/efi").exists() {
        return true;
    }
    fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
        .is_ok_and(|bytes| bytes.get(4) == Some(&0))
}

#[derive(Debug)]
struct Gpu {
    slot: String,
    vendor: String,
    device: String,
    driver: String,
}

impl Gpu {
    fn read(path: &Path) -> Option<Self> {
        let attr = |name: &str| {
            fs::read_to_string(path.join(name))
                .ok()
                .map(|s| s.trim().trim_start_matches("0x").to_ascii_lowercase())
        };
        if !attr("class")?.starts_with("03") {
            return None;
        }
        Some(Self {
            slot: path.file_name()?.to_str()?.into(),
            vendor: attr("vendor")?,
            device: attr("device")?,
            driver: fs::read_link(path.join("driver"))
                .ok()
                .and_then(|p| p.file_name()?.to_str().map(str::to_owned))
                .unwrap_or_else(|| "None".into()),
        })
    }

    fn name(&self) -> String {
        let vendor = match self.vendor.as_str() {
            "10de" => "NVIDIA",
            "1002" => "AMD",
            "8086" => "Intel",
            _ => "Graphics adapter",
        };
        let details = Command::new("/usr/bin/lspci")
            .env("LC_ALL", "C")
            .args(["-vmm", "-s", &self.slot])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let Some(model) = details
            .as_deref()
            .and_then(|text| text.lines().find_map(|s| s.strip_prefix("Device:")))
        else {
            return format!("{vendor} {}:{}", self.vendor, self.device);
        };
        let model = model.trim();
        let model = model
            .split_once('[')
            .and_then(|(_, s)| s.strip_suffix(']'))
            .unwrap_or(model);
        if vendor == "Graphics adapter" || model.starts_with(vendor) {
            model.to_owned()
        } else {
            format!("{vendor} {model}")
        }
    }
}

#[derive(Debug)]
pub struct Card {
    pub name: String,
    pub detail: String,
    pub status: String,
    pub install: Option<Driver>,
}

fn installed(package: &str) -> bool {
    Command::new("/usr/bin/dpkg-query")
        .args(["-W", "-f=${db:Status-Status}", package])
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout == b"installed")
}

// A proprietary package changes module selection for every NVIDIA card.
fn supported(gpus: &[Gpu], ids: &str) -> bool {
    gpus.iter().filter(|gpu| gpu.vendor == "10de").all(|gpu| {
        let id = format!("10de{}", gpu.device);
        ids.lines()
            .any(|line| line.trim().eq_ignore_ascii_case(&id))
    })
}

fn nvidia(gpus: &[Gpu]) -> (String, Option<Driver>) {
    let ids = fs::read_to_string(NVIDIA_IDS).ok();
    let active = gpus
        .iter()
        .filter(|gpu| gpu.vendor == "10de")
        .all(|gpu| gpu.driver == "nvidia");
    if installed("nvidia-kernel-dkms") && installed("nvidia-driver") {
        let Ok(check) = check_nvidia() else {
            return (
                "Cannot verify NVIDIA kernel modules. Check DKMS before restarting.".into(),
                None,
            );
        };
        if !check.status.success() {
            return ("NVIDIA modules failed verification. Check DKMS and kernel headers before restarting.".into(), None);
        }
        let version = fs::read_to_string("/sys/module/nvidia/version").unwrap_or_default();
        let version = version.trim();
        let verified = String::from_utf8_lossy(&check.stdout);
        if active && verified.split_whitespace().nth(1) == Some(version) {
            return (
                format!("NVIDIA {version} active. Kernel modules verified."),
                None,
            );
        }
        let status = if ids.as_deref().is_none_or(|ids| !supported(gpus, ids)) {
            "NVIDIA is installed. Check GPU compatibility before restarting.".into()
        } else if secure_boot_disabled() {
            "NVIDIA modules verified. Restart to load the installed driver.".into()
        } else {
            "Check Secure Boot key enrollment before restarting.".into()
        };
        return (status, None);
    }
    nvidia_offer(
        gpus,
        ids.as_deref(),
        secure_boot_disabled(),
        kernels().is_ok(),
    )
}

fn nvidia_offer(
    gpus: &[Gpu],
    ids: Option<&str>,
    boot_ready: bool,
    kernel_known: bool,
) -> (String, Option<Driver>) {
    if gpus
        .iter()
        .any(|g| g.vendor == "10de" && !matches!(g.driver.as_str(), "None" | "nouveau"))
    {
        return (
            "Another driver is in use. Automatic replacement is unavailable.".into(),
            None,
        );
    }
    let Some(ids) = ids else {
        return (
            "Install Debian's detection tools to check compatibility.".into(),
            Some(Driver::Detector),
        );
    };
    if !supported(gpus, ids) {
        return (
            "No verified NVIDIA driver for this combination of GPUs. Keep the current driver."
                .into(),
            None,
        );
    }
    if !boot_ready {
        return (
            "Secure Boot is enabled or unknown. Check module signing and key enrollment manually."
                .into(),
            None,
        );
    }
    if !kernel_known {
        return (
            "Cannot identify the boot kernel. Check /vmlinuz before installing.".into(),
            None,
        );
    }
    ("NVIDIA proprietary driver with Vulkan recommended. Settings will install headers first and verify the modules.".into(), Some(Driver::Nvidia))
}

fn mesa(driver: Driver, installed: impl Fn(&str) -> bool) -> (String, Option<Driver>) {
    if driver.packages().iter().all(|id| installed(id)) {
        (format!("{} installed.", driver.name()), None)
    } else {
        (
            format!(
                "{} recommended. The kernel provides the display driver.",
                driver.name()
            ),
            Some(driver),
        )
    }
}

pub fn scan() -> io::Result<Vec<Card>> {
    let mut gpus: Vec<_> = fs::read_dir("/sys/bus/pci/devices")?
        .filter_map(Result::ok)
        .filter_map(|entry| Gpu::read(&entry.path()))
        .collect();
    gpus.sort_by(|a, b| a.slot.cmp(&b.slot));
    let live = senin_update::live_session();
    let mut nv = None;
    Ok(gpus
        .iter()
        .map(|gpu| {
            let (mut status, mut install) = match (gpu.vendor.as_str(), gpu.driver.as_str()) {
                ("10de", _) => nv.get_or_insert_with(|| nvidia(&gpus)).clone(),
                ("1002", "amdgpu" | "radeon" | "None") => mesa(Driver::Amd, installed),
                ("8086", "i915" | "xe" | "None") => mesa(Driver::Intel, installed),
                _ => ("No additional driver is available.".into(), None),
            };
            if live {
                status = "Install SeninOS before changing graphics drivers.".into();
                install = None;
            }
            Card {
                name: gpu.name(),
                detail: format!(
                    "{}:{}  ·  Kernel driver  {}",
                    gpu.vendor, gpu.device, gpu.driver
                ),
                status,
                install,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(vendor: &str, device: &str, driver: &str) -> Gpu {
        Gpu {
            slot: String::new(),
            vendor: vendor.into(),
            device: device.into(),
            driver: driver.into(),
        }
    }

    #[test]
    fn prepares_headers_for_both_running_and_default_kernels() {
        let releases = ["6.12.1-amd64".into(), "6.12.2+deb13-amd64".into()];
        let missing = prerequisites(&releases, |_| false);
        assert_eq!(
            missing,
            [
                "build-essential",
                "linux-headers-amd64",
                "linux-headers-6.12.1-amd64",
                "linux-headers-6.12.2+deb13-amd64"
            ]
        );
        let next_only = prerequisites(&releases, |k| k == releases[0]);
        assert_eq!(next_only.len(), 3);
        assert_eq!(next_only[2], missing[3]);
    }

    #[test]
    fn nvidia_checks_every_gpu_and_requires_a_known_boot_configuration() {
        let mut gpus = vec![gpu("10de", "1c82", "nouveau"), gpu("8086", "1234", "i915")];
        let ids = Some("10DE1C82\n10DE2204\n");
        assert_eq!(nvidia_offer(&gpus, ids, true, true).1, Some(Driver::Nvidia));
        assert_eq!(
            nvidia_offer(&gpus, None, true, true).1,
            Some(Driver::Detector)
        );
        assert_eq!(nvidia_offer(&gpus, ids, false, true).1, None);
        assert_eq!(nvidia_offer(&gpus, ids, true, false).1, None);
        gpus.push(gpu("10de", "ffff", "nouveau"));
        assert_eq!(nvidia_offer(&gpus, ids, true, true).1, None);
        gpus[2] = gpu("10de", "2204", "vfio-pci");
        assert_eq!(nvidia_offer(&gpus, ids, true, true).1, None);
        gpus[2].driver = "None".into();
        assert_eq!(nvidia_offer(&gpus, ids, true, true).1, Some(Driver::Nvidia));
        assert!(Driver::Nvidia.packages().contains(&"nvidia-kernel-dkms"));
    }

    #[test]
    fn graphics_driver_installs_include_the_vulkan_loader_and_tools() {
        for driver in [Driver::Nvidia, Driver::Amd, Driver::Intel] {
            assert!(driver.packages().contains(&"libvulkan1"));
            assert!(driver.packages().contains(&"vulkan-tools"));
        }
        assert!(Driver::Nvidia.packages().contains(&"nvidia-vulkan-icd"));
        assert_eq!(Driver::parse("nvidia-vulkan-icd"), None);
        assert_eq!(
            Driver::Nvidia.install_packages(false),
            Driver::Nvidia.packages()
        );
        let multiarch = Driver::Nvidia.install_packages(true);
        assert!(multiarch.contains(&"nvidia-driver-libs:i386"));
        assert!(multiarch.contains(&"nvidia-vulkan-icd:i386"));
    }

    #[test]
    fn mesa_uses_vendor_firmware_and_skips_complete_installations() {
        for (driver, firmware) in [
            (Driver::Intel, "firmware-intel-graphics"),
            (Driver::Amd, "firmware-amd-graphics"),
        ] {
            assert_eq!(mesa(driver, |_| true).1, None);
            assert_eq!(mesa(driver, |id| id != firmware).1, Some(driver));
            assert_eq!(mesa(driver, |id| id != "libgl1-mesa-dri").1, Some(driver));
            assert!(!driver.packages().iter().any(|id| id.contains("nvidia")));
        }
    }

    #[test]
    #[ignore = "read-only check of local PCI devices and Debian driver state"]
    fn local_hardware() {
        for card in scan().unwrap() {
            println!("{card:?}");
        }
    }
}
