import { Link } from 'react-router';

export function ClerkSetup() {
  return (
    <section className="card md-form md-oauth" aria-labelledby="clerk-h">
      <h2 id="clerk-h" className="section-title">
        Как подключить
      </h2>
      <div className="md-oauth-part">
        <h3>Приложение в Clerk</h3>
        <ol>
          <li>На clerk.com создайте приложение и выберите способы входа: почту и нужные соцсети. Почту лучше оставить: по подтверждённой почте кабинет узнаёт клиентов, которые уже входили на сайт.</li>
          <li>В Configure → API keys скопируйте Publishable key и Secret key в поля ниже. Оба ключа берутся из одного окружения.</li>
          <li>Письма с кодами входа отправляет Clerk, модуль «Почта» для них не нужен.</li>
        </ol>
      </div>
      <div className="md-oauth-part">
        <h3>Тестовые ключи</h3>
        <ol>
          <li>Ключи pk_test_ и sk_test_ дают окружение Development: форма заработает сразу, но с пометкой Development mode и лимитами Clerk. Ими удобно проверить вход до запуска.</li>
        </ol>
      </div>
      <div className="md-oauth-part">
        <h3>Боевые ключи</h3>
        <ol>
          <li>В Clerk создайте окружение Production и укажите домен кабинета. Если кабинет открыт на поддомене, укажите корневой домен.</li>
          <li>Clerk покажет DNS-записи, среди них CNAME для clerk.ваш-домен: добавьте их у регистратора и дождитесь проверки в Clerk.</li>
          <li>Для Google, Apple и других соцсетей в Production нужны свои ключи от этих сервисов: Clerk попросит их в настройках каждой соцсети.</li>
          <li>Скопируйте ключи pk_live_ и sk_live_ в поля ниже.</li>
        </ol>
      </div>
      <p className="muted">
        Форма появляется, когда в{' '}
        <Link className="link" to="/admin/settings/general">
          «Настройки → Общие»
        </Link>{' '}
        задан «Адрес сервиса» с https, и вход принимается только с этого адреса. Адрес задаётся при установке вместе с сертификатом, сменить его можно командой stealthnet domain на сервере. На бесплатном тарифе Clerk под формой есть строка «Secured by Clerk».
      </p>
    </section>
  );
}
