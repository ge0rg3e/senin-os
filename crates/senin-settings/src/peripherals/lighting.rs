use super::*;
use Fx::*;
impl Kind {
    pub fn effects(self) -> &'static [Fx] {
        match self {
            Pulsar(_) => &[],
            Sabre(_) => &[Static, Off],
            Mouse(..) => &[Static, Breathe, Spectrum, Reactive, Off],
            Keyboard(..) => &[Static, Breathe, Spectrum, Wave, Reactive, Stars, Off],
            Redragon => &[
                Static, Breathe, Spectrum, Wave, Reactive, Ripple, Stars, Off,
            ],
            G915 => &[Static, Breathe, Spectrum, Wave, Ripple, Off],
            G213 => &[Static, Breathe, Spectrum, Wave, Off],
            _ => &[Static, Breathe, Spectrum, Off],
        }
    }
}
impl Light {
    pub fn scaled(self) -> [u8; 3] {
        self.rgb().map(|v| {
            if self.fx == Off {
                0
            } else {
                (v as u16 * self.brightness as u16 / 100) as u8
            }
        })
    }
    fn rgb(self) -> [u8; 3] {
        let [_, r, g, b] = self.color.to_be_bytes();
        [r, g, b]
    }
}
pub(super) fn apply(f: &File, k: Kind, l: Light) -> Result<()> {
    ensure!(k.effects().contains(&l.fx), "Effect unavailable");
    let [r, g, b] = l.rgb();
    let s = l.speed.clamp(1, 4);
    let d = 1 + l.left as u8;
    let brightness = (l.brightness as u16 * 255 / 100) as u8;
    match k {
        Keyboard(_, t, false) => {
            let data = match l.fx {
                Static => vec![6, r, g, b],
                Breathe => vec![3, 1, r, g, b, 0, 0, 0],
                Spectrum => vec![4],
                Wave => vec![1, d],
                Reactive => vec![2, s, r, g, b],
                Stars => vec![25, 1, s.min(3), r, g, b, 0, 0, 0],
                _ => vec![0],
            };
            razer(f, t, 3, 10, &data)?;
            razer(f, t, 3, 3, &[1, 5, brightness])?;
        }
        Keyboard(_, t, true) | Mouse(t, ..) => {
            let led = if matches!(k, Mouse(..)) { 4 } else { 5 };
            let mut data = vec![1, led, 0, 0, 0, 0];
            data[2] = match l.fx {
                Static => 1,
                Breathe => 2,
                Spectrum => 3,
                Wave => 4,
                Reactive => 5,
                Stars => 7,
                _ => 0,
            };
            if l.fx == Wave {
                data[3] = d;
                data[4] = 40
            }
            if matches!(l.fx, Static | Breathe | Reactive | Stars) {
                data[3] = (l.fx == Breathe) as u8;
                data[4] = match l.fx {
                    Stars => s.min(3),
                    Reactive => s,
                    _ => 0,
                };
                data[5] = 1;
                data.extend(if led == 4 { l.scaled() } else { l.rgb() });
            }
            razer(f, t, 15, 2, &data)?;
            if led == 5 {
                razer(f, t, 15, 4, &[1, 5, brightness])?;
            }
        }
        Redragon => {
            let mut p = [0u8; 64];
            p[0] = 4;
            p[3] = 6;
            p[4] = 8;
            let mode = match l.fx {
                Spectrum => 4,
                Wave => 2,
                Breathe => 5,
                Reactive => 7,
                Ripple => 8,
                Stars => 10,
                _ => 6,
            };
            let speed = if matches!(mode, 4 | 6) {
                3
            } else {
                [0, 0, 2, 3, 5][s as usize]
            };
            p[8..16].copy_from_slice(&[
                mode,
                if l.fx == Off { 0 } else { l.brightness / 25 },
                speed,
                2 - d,
                (mode == 2) as u8,
                r,
                g,
                b,
            ]);
            let sum: u16 = p[3..].iter().map(|v| *v as u16).sum();
            p[1..3].copy_from_slice(&sum.to_le_bytes());
            send(f, &p)?;
        }
        _ => {
            for packet in logitech(k, l) {
                send(f, &packet)?;
                sleep(Duration::from_millis(5))
            }
        }
    }
    Ok(())
}
fn logitech(k: Kind, l: Light) -> Vec<[u8; 20]> {
    let pkt = |feature, cmd| {
        let mut p = [0; 20];
        p[..4].copy_from_slice(&[17, 255, feature, cmd]);
        p
    };
    let mode = match l.fx {
        Static => 1,
        Breathe => 2,
        Spectrum => 3,
        Wave => 4,
        Ripple => 5,
        _ => 0,
    };
    let speed = [0u16, 10, 50, 128, 200][l.speed.clamp(1, 4) as usize];
    let [h, lo] = (speed * 100).to_be_bytes();
    let mut out = vec![];
    if k == G213 && mode == 0 {
        for i in 1..=5 {
            let mut p = pkt(12, 58);
            p[4] = i;
            p[5] = 1;
            p[9] = 2;
            out.push(p)
        }
        return out;
    }
    if k == G915 {
        out.extend([pkt(14, 62), pkt(14, 30)])
    }
    for zone in if k == G915 { [1, 0] } else { [0, 1] } {
        if zone == 1 && (k == G213 || k == G915 && mode == 0) {
            continue;
        }
        let mut p = match k {
            G213 => pkt(12, 60),
            G915 => pkt(9, 30),
            G910Spark => pkt(16, 59),
            _ => pkt(13, 61),
        };
        p[4] = zone;
        p[5] = mode;
        p[6..9].copy_from_slice(&l.scaled());
        if k == G915 {
            if zone == 0 {
                p[5] = [0, 1, 3, 2, 2, 1][mode as usize]
            }
            match (zone, mode) {
                (_, 1) | (0, 5) => p[9] = 2,
                (_, 2) => p[9..11].copy_from_slice(&[h, lo]),
                (_, 3) | (0, 4) => p[11..13].copy_from_slice(&[h, lo]),
                (_, 4) => {
                    p[12] = lo;
                    p[13] = 1;
                    p[15] = h
                }
                (_, 5) => p[11] = speed as u8,
                _ => (),
            }
            p[16] = 1
        } else {
            match mode {
                2 => {
                    p[9] = h;
                    p[10] = lo;
                    p[12] = 100
                }
                3 => p[11..14].copy_from_slice(&[h, lo, 100]),
                4 => {
                    p[11] = h;
                    p[12] = lo;
                    p[13] = if l.left { 6 } else { 1 };
                    p[15] = h
                }
                _ => (),
            }
        }
        out.push(p)
    }
    match k {
        RomerG => out.push(pkt(12, 93)),
        G910Spark => out.push(pkt(15, 95)),
        _ => (),
    }
    out
}
#[test]
fn logitech_zones() {
    let l = Light {
        fx: Fx::Off,
        ..Light::default()
    };
    let packets = logitech(G213, l);
    assert_eq!(packets.len(), 5);
    assert_eq!(&packets[4][..10], &[17, 255, 12, 58, 5, 1, 0, 0, 0, 2]);
    assert_eq!(logitech(G915, l).len(), 3);
    assert_eq!(&logitech(RomerG, l)[2][..4], &[17, 255, 12, 93]);
}
