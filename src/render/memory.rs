//! Render targets, each with its own memory allocation outside
//! `iron_oxide`'s pools.

use iron_oxide::graphics::{VkBase, allocate, find_memory_type};
use pyronyx::vk::{self, MemoryPropertyFlags};

pub struct DeviceImage {
    pub image: vk::Image,
    pub view: vk::ImageView,
    memory: vk::DeviceMemory,
}

impl DeviceImage {
    /// A transient attachment: never read back, so on GPUs with lazily
    /// allocated memory it may never get backing storage at all.
    pub fn attachment(
        base: &VkBase,
        extent: vk::Extent2D,
        format: vk::Format,
        samples: vk::SampleCountFlags,
        usage: vk::ImageUsageFlags,
        aspect: vk::ImageAspectFlags,
    ) -> Self {
        let usage = usage | vk::ImageUsageFlags::TransientAttachment;
        Self::create(
            base,
            extent,
            format,
            samples,
            usage,
            aspect,
            MemoryPropertyFlags::LazilyAllocated,
        )
    }

    /// A single-sampled image whose contents are kept, such as one read back.
    pub fn kept(
        base: &VkBase,
        extent: vk::Extent2D,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        aspect: vk::ImageAspectFlags,
    ) -> Self {
        let samples = vk::SampleCountFlags::Type1;
        Self::create(
            base,
            extent,
            format,
            samples,
            usage,
            aspect,
            MemoryPropertyFlags::empty(),
        )
    }

    /// Prefers device-local memory with `preferred` too.
    fn create(
        base: &VkBase,
        extent: vk::Extent2D,
        format: vk::Format,
        samples: vk::SampleCountFlags,
        usage: vk::ImageUsageFlags,
        aspect: vk::ImageAspectFlags,
        preferred: MemoryPropertyFlags,
    ) -> Self {
        let device = &base.device;
        let info = vk::ImageCreateInfo {
            image_type: vk::ImageType::Type2D,
            format,
            extent: vk::Extent3D {
                width: extent.width,
                height: extent.height,
                depth: 1,
            },
            mip_levels: 1,
            array_layers: 1,
            samples,
            tiling: vk::ImageTiling::Optimal,
            usage,
            sharing_mode: vk::SharingMode::Exclusive,
            initial_layout: vk::ImageLayout::Undefined,
            ..Default::default()
        };
        let image = device.create_image(&info, None).unwrap();

        let requirements = device.get_image_memory_requirements(image);
        let type_index = find_memory_type(
            base,
            requirements.memory_type_bits,
            MemoryPropertyFlags::DeviceLocal | preferred,
        )
        .or_else(|| {
            find_memory_type(
                base,
                requirements.memory_type_bits,
                MemoryPropertyFlags::DeviceLocal,
            )
        })
        .expect("no device-local memory for an image");
        let memory = allocate(base, requirements.size, type_index);
        device.bind_image_memory(image, memory, 0).unwrap();

        let view = device
            .create_image_view(
                &vk::ImageViewCreateInfo {
                    image,
                    view_type: vk::ImageViewType::Type2D,
                    format,
                    subresource_range: vk::ImageSubresourceRange {
                        aspect_mask: aspect,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    ..Default::default()
                },
                None,
            )
            .unwrap();

        Self {
            image,
            view,
            memory,
        }
    }

    pub fn destroy(&self, device: &vk::Device) {
        device.destroy_image_view(self.view, None);
        device.destroy_image(self.image, None);
        device.free_memory(self.memory, None);
    }
}
