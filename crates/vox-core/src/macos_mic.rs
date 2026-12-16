// 다른 앱이 마이크 입력을 쓰는 중인지(통화·회의) CoreAudio 프로세스 목록으로 읽는다 — 녹음은 하지 않는다
use std::os::raw::c_void;

#[repr(C)]
struct AudioObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

pub struct MacosMic;

impl MacosMic {
    const SYSTEM_OBJECT: u32 = 1;
    const SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
    /// kAudioHardwarePropertyProcessObjectList (macOS 14.2+)
    const PROCESS_OBJECT_LIST: u32 = u32::from_be_bytes(*b"prs#");
    /// kAudioProcessPropertyIsRunningInput — 메뉴 막대의 주황색 마이크 표시와 같은 신호다.
    const IS_RUNNING_INPUT: u32 = u32::from_be_bytes(*b"piri");

    fn address(selector: u32) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress {
            selector,
            scope: Self::SCOPE_GLOBAL,
            element: 0,
        }
    }

    /// `AudioObjectGetPropertyDataSize`가 돌려준 바이트 크기에서 안전하게 할당할 `u32` 원소 수와
    /// 4바이트로 정렬된 버퍼 바이트 크기를 계산한다. 원소가 0개면 `None`.
    fn buffer_layout(reported_bytes: u32) -> Option<(usize, u32)> {
        let elem_size = std::mem::size_of::<u32>();
        let count = (reported_bytes as usize) / elem_size;
        if count == 0 {
            return None;
        }
        let buf_size = (count * elem_size) as u32;
        Some((count, buf_size))
    }

    /// `AudioObjectGetPropertyData`가 실제로 쓴 바이트 수를 할당된 `capacity` 안의 유효 원소 수로 자른다.
    fn populated_count(written_bytes: u32, capacity: usize) -> usize {
        ((written_bytes as usize) / std::mem::size_of::<u32>()).min(capacity)
    }

    /// 사용 중이면 `Some(true)`, 아니면 `Some(false)`, 읽을 수 없으면(예: macOS 14.2 미만) `None`.
    pub fn is_in_use() -> Option<bool> {
        let list = Self::address(Self::PROCESS_OBJECT_LIST);
        let mut size: u32 = 0;
        // SAFETY: 주소·출력 포인터는 이 스택 프레임 안에서 유효하고, 크기는 CoreAudio가 채운다.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                Self::SYSTEM_OBJECT,
                &list,
                0,
                std::ptr::null(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        if size == 0 {
            return Some(false);
        }
        let Some((count, mut buf_size)) = Self::buffer_layout(size) else {
            return Some(false);
        };
        let mut processes = vec![0u32; count];
        // SAFETY: `processes`는 `count`개의 `u32`(`buf_size` 바이트)를 담고 `count > 0`이므로 비어 있지 않다.
        // CoreAudio는 `buf_size`를 넘겨 쓰지 않는다.
        let status = unsafe {
            AudioObjectGetPropertyData(
                Self::SYSTEM_OBJECT,
                &list,
                0,
                std::ptr::null(),
                &mut buf_size,
                processes.as_mut_ptr().cast(),
            )
        };
        if status != 0 {
            return None;
        }
        let populated = Self::populated_count(buf_size, count);
        let running_input = Self::address(Self::IS_RUNNING_INPUT);
        Some(processes[..populated].iter().any(|&process| {
            let mut value: u32 = 0;
            let mut value_size = std::mem::size_of::<u32>() as u32;
            // SAFETY: 출력은 u32 하나이며 그 크기를 넘긴다.
            let status = unsafe {
                AudioObjectGetPropertyData(
                    process,
                    &running_input,
                    0,
                    std::ptr::null(),
                    &mut value_size,
                    (&mut value as *mut u32).cast(),
                )
            };
            status == 0 && value != 0
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_layout_returns_none_for_zero_or_sub_element_sizes() {
        assert_eq!(MacosMic::buffer_layout(0), None);
        assert_eq!(MacosMic::buffer_layout(1), None);
        assert_eq!(MacosMic::buffer_layout(3), None);
    }

    #[test]
    fn buffer_layout_rounds_byte_size_down_to_u32_alignment() {
        assert_eq!(MacosMic::buffer_layout(4), Some((1, 4)));
        assert_eq!(MacosMic::buffer_layout(10), Some((2, 8)));
        assert_eq!(MacosMic::buffer_layout(16), Some((4, 16)));
        assert_eq!(MacosMic::buffer_layout(19), Some((4, 16)));
    }

    #[test]
    fn populated_count_clamps_to_allocated_capacity_and_ignores_trailing_bytes() {
        assert_eq!(MacosMic::populated_count(0, 4), 0);
        assert_eq!(MacosMic::populated_count(3, 4), 0);
        assert_eq!(MacosMic::populated_count(8, 4), 2);
        assert_eq!(MacosMic::populated_count(10, 4), 2);
        assert_eq!(MacosMic::populated_count(32, 4), 4);
    }

    /// 실제 오디오 시스템을 읽는다. 로컬에서 `cargo test -- --ignored macos_mic`로 확인한다.
    #[test]
    #[ignore]
    fn reads_the_process_input_state_on_this_mac() {
        let state = MacosMic::is_in_use();
        eprintln!("mic in use: {state:?}");
        assert!(state.is_some());
    }
}
