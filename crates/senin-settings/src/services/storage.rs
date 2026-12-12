use super::{run, Action, Result, Row};

pub(super) fn list() -> Result<Vec<Row>> {
    let output = run(
        "/usr/bin/lsblk",
        &[
            "-rpno",
            "PATH,TYPE,RM,TRAN,PKNAME,FSTYPE,MOUNTPOINT,LABEL,MAJ:MIN,SERIAL,UUID",
        ],
    )?;
    Ok(parse(&output))
}

pub(crate) fn parse(output: &str) -> Vec<Row> {
    // lsblk raw output escapes whitespace in field values and leaves empty
    // columns in place. Never offer system volumes or disks hosting them.
    let devices: Vec<[&str; 11]> = output
        .lines()
        .filter_map(|line| line.split(' ').collect::<Vec<_>>().try_into().ok())
        .collect();
    let mut rows = Vec::new();
    for disk in devices.iter().filter(|d| {
        d[1] == "disk" && (d[2] == "1" || d[3] == "usb") && !d[0].starts_with("/dev/fd")
    }) {
        let volumes: Vec<_> = devices
            .iter()
            .filter(|v| v[0] == disk[0] || v[4] == disk[0])
            .collect();
        if volumes.iter().any(|v| {
            !v[6].is_empty()
                && !["/media/", "/run/media/", "/mnt/"]
                    .iter()
                    .any(|root| v[6].starts_with(root))
                || devices
                    .iter()
                    .any(|child| child[4] == v[0] && child[1] != "part")
        }) {
            continue;
        }
        let identity = format!(
            "{}:{}:{}",
            disk[8],
            disk[9],
            volumes.iter().map(|v| v[10]).collect::<Vec<_>>().join(",")
        );
        let mut add = |v: &[&str; 11], operation, button, detail: String| {
            let title = if v[7].is_empty() {
                v[0].to_owned()
            } else {
                v[7].replace("\\x20", " ")
            };
            rows.push(Row {
                title,
                detail,
                button,
                action: Action::Storage {
                    operation,
                    device: v[0].into(),
                    identity: identity.clone(),
                },
            });
        };
        for v in &volumes {
            if v[5].is_empty()
                || matches!(
                    v[5],
                    "swap" | "crypto_LUKS" | "LVM2_member" | "linux_raid_member"
                )
            {
                continue;
            }
            if v[6].is_empty() {
                add(
                    v,
                    "mount",
                    "Mount",
                    format!("{}  ·  Not mounted", v[5].to_uppercase()),
                );
            } else {
                add(v, "unmount", "Unmount", v[6].replace("\\x20", " "));
            }
        }
        if volumes.iter().all(|v| v[6].is_empty()) {
            add(disk, "power-off", "Eject", "Safe removal".into());
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_usb_volume_can_share_its_eject_control() {
        let rows =
            parse("/dev/fd0 disk 1      2:0  \n/dev/sda disk 1 usb  ext4  SeninUSB 8:0 ABC 123\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "SeninUSB");
        assert!(rows[0].shares_drive(&rows[1]));
    }
    #[test]
    fn eject_only_after_every_volume_is_unmounted() {
        let sample="/dev/sdb disk 1 usb     8:16 ABC \n/dev/sdb1 part 1  /dev/sdb vfat /media/me/USB USB 8:17  ABCD\n/dev/sdb2 part 1  /dev/sdb ext4  DATA 8:18  DATA\n";
        let buttons = |text: &str| {
            parse(text)
                .into_iter()
                .map(|row| row.button)
                .collect::<Vec<_>>()
        };
        assert_eq!(buttons(sample), ["Unmount", "Mount"]);
        assert_eq!(
            buttons(&sample.replace("/media/me/USB", "")),
            ["Mount", "Mount", "Eject"]
        );
        assert!(buttons(&sample.replace("/media/me/USB", "/")).is_empty());
        assert!(buttons(&sample.replace("disk 1 usb", "disk 0 sata")).is_empty());
    }
}
