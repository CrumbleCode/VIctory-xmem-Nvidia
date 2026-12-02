/* vkprobe: what `run.sh doctor` asks of the Vulkan driver, one line a card:
 *
 *   gpu <index> <vendor> <api> <driver> <name>
 *   ext <index> <name> yes|NO          (each extension the setup needs)
 *   feature <index> <name> yes|NO
 *
 * libvulkan.so.1 is opened at run time, so it builds without the loader's
 * development files. No layer is asked for: the driver alone answers. */
#define VK_NO_PROTOTYPES
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

static const char *wanted[] = {
   "VK_KHR_external_memory_fd",       /* the layer: title memory shared with the card */
   "VK_EXT_external_memory_dma_buf",  /* the layer */
   "VK_KHR_timeline_semaphore",       /* the layer: binds on a queue of its own */
   "VK_EXT_descriptor_heap",          /* vkd3d-proton's descriptor heap path */
   "VK_EXT_descriptor_buffer",        /* vkd3d-proton, where the heap is missing */
   "VK_KHR_maintenance5",
   "VK_EXT_mesh_shader",              /* the title's vertex programs run as mesh programs */
   "VK_KHR_ray_query",                /* ray tracing */
   "VK_KHR_acceleration_structure",
   "VK_KHR_pipeline_binary",
   "VK_EXT_memory_budget",
};

int
main(void)
{
   void *lib = dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL);
   if (!lib) {
      printf("error no libvulkan.so.1: %s\n", dlerror());
      return 2;
   }
   PFN_vkGetInstanceProcAddr gipa = (PFN_vkGetInstanceProcAddr)dlsym(lib, "vkGetInstanceProcAddr");
   PFN_vkCreateInstance create = (PFN_vkCreateInstance)gipa(NULL, "vkCreateInstance");
   VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, NULL, "vkprobe", 1, NULL, 0, VK_API_VERSION_1_3};
   VkInstanceCreateInfo ci = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, NULL, 0, &app};
   VkInstance inst;
   if (!create || create(&ci, NULL, &inst)) {
      printf("error no Vulkan instance\n");
      return 2;
   }
#define I(name) PFN_vk##name name = (PFN_vk##name)gipa(inst, "vk" #name)
   I(EnumeratePhysicalDevices);
   I(GetPhysicalDeviceProperties);
   I(EnumerateDeviceExtensionProperties);
   I(GetPhysicalDeviceFeatures);
#undef I
   uint32_t n = 0;
   EnumeratePhysicalDevices(inst, &n, NULL);
   VkPhysicalDevice *devs = calloc(n ? n : 1, sizeof(*devs));
   EnumeratePhysicalDevices(inst, &n, devs);
   for (uint32_t d = 0; d < n; d++) {
      VkPhysicalDeviceProperties p;
      GetPhysicalDeviceProperties(devs[d], &p);
      printf("gpu %u %04x %u.%u.%u %u %s\n", d, p.vendorID, VK_API_VERSION_MAJOR(p.apiVersion),
             VK_API_VERSION_MINOR(p.apiVersion), VK_API_VERSION_PATCH(p.apiVersion), p.driverVersion, p.deviceName);
      uint32_t m = 0;
      EnumerateDeviceExtensionProperties(devs[d], NULL, &m, NULL);
      VkExtensionProperties *ext = calloc(m ? m : 1, sizeof(*ext));
      EnumerateDeviceExtensionProperties(devs[d], NULL, &m, ext);
      for (size_t w = 0; w < sizeof(wanted) / sizeof(*wanted); w++) {
         int have = 0;
         for (uint32_t e = 0; e < m && !have; e++)
            have = !strcmp(ext[e].extensionName, wanted[w]);
         printf("ext %u %s %s\n", d, wanted[w], have ? "yes" : "NO");
      }
      free(ext);
      VkPhysicalDeviceFeatures f;
      GetPhysicalDeviceFeatures(devs[d], &f);
      printf("feature %u sparseBinding %s\n", d, f.sparseBinding ? "yes" : "NO");
      printf("feature %u sparseResidencyBuffer %s\n", d, f.sparseResidencyBuffer ? "yes" : "NO");
      printf("feature %u shaderInt64 %s\n", d, f.shaderInt64 ? "yes" : "NO");
   }
   free(devs);
   return 0;
}
