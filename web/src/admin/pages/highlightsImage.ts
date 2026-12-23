import { ApiError, upload } from '../../lib/api';
import { weight } from '../miniapp/fields';
import { cutOf, HIGHLIGHTS_API, type Picture, type Place } from './highlightsModel';

export const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp'];
const FILE_MAX = 30 * 1024 * 1024;
const QUALITIES = [0.86, 0.75, 0.6, 0.45];

function problem(message: string): ApiError {
  return new ApiError(0, 'highlights_image', message);
}

function jpeg(canvas: HTMLCanvasElement, quality: number): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', quality));
}

async function shrink(file: File, place: Place, max: number): Promise<Blob> {
  const bitmap = await createImageBitmap(file).catch(() => {
    throw problem('Картинка не открылась: попробуйте другую');
  });
  try {
    const cut = cutOf(place, bitmap.width, bitmap.height);
    if (!cut) {
      throw problem(place === 'cover' ? 'Обложка слишком маленькая: нужно от 64 точек' : 'Баннер слишком маленький или узкий: лучше всего 1080×1920');
    }
    const canvas = document.createElement('canvas');
    canvas.width = cut.width;
    canvas.height = cut.height;
    const paint = canvas.getContext('2d');
    if (!paint) {
      throw problem('Картинка не открылась: попробуйте другую');
    }
    paint.fillStyle = '#fff';
    paint.fillRect(0, 0, cut.width, cut.height);
    paint.imageSmoothingQuality = 'high';
    paint.drawImage(bitmap, cut.sx, cut.sy, cut.sw, cut.sh, 0, 0, cut.width, cut.height);
    for (const quality of QUALITIES) {
      const blob = await jpeg(canvas, quality);
      if (blob && blob.size <= max) {
        return blob;
      }
    }
    throw problem(`Картинка не уменьшилась до ${weight(max)}: возьмите попроще`);
  } finally {
    bitmap.close();
  }
}

export async function sendPicture(file: File, place: Place, max: number): Promise<Picture> {
  if (!IMAGE_TYPES.includes(file.type)) {
    throw problem('Подходят только PNG, JPEG и WebP');
  }
  if (file.size > FILE_MAX) {
    throw problem(`Файл больше ${weight(FILE_MAX)}`);
  }
  const saved = await upload<Picture>(`${HIGHLIGHTS_API}/images/${place}`, await shrink(file, place, max));
  return { tag: saved.tag, kind: saved.kind };
}
