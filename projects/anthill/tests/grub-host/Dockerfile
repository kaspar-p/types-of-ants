# A host as `ah system apply-grub-file` sees it: the hosts' Ubuntu release, its grub and a kernel to
# boot, for apply_grub_file.rs's tests. grub-probe answers for a disk, see its own comment.
FROM ubuntu:22.04

RUN apt-get update \
  && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends grub-common grub2-common \
  && rm -rf /var/lib/apt/lists/*

COPY grub-probe /usr/sbin/grub-probe
RUN mkdir -p /boot/grub /etc/default/grub.d \
  && touch /boot/vmlinuz-6.1.54-10001 /boot/initrd.img-6.1.54-10001 \
  && update-grub

CMD ["sleep", "infinity"]
