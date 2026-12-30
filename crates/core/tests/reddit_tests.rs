use protube_core::reddit::parse_reddit_embed_html;

#[test]
fn test_parse_reddit_embed_rejects_text_post_cleanly() {
    let html = r#"
        <div data-faceplate-tracking-context="{&quot;post&quot;:{&quot;id&quot;:&quot;t3_1ywh4y3&quot;,&quot;url&quot;:&quot;https://www.reddit.com/r/BangaloreDate/comments/1ywh4y3/sample/&quot;,&quot;type&quot;:&quot;text&quot;},&quot;subreddit&quot;:{&quot;name&quot;:&quot;bangaloredate&quot;}}"></div>
    "#;
    let err = parse_reddit_embed_html(
        html,
        "https://www.reddit.com/r/BangaloreDate/comments/1ywh4y3/sample/",
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("text-only"));
}

#[test]
fn test_parse_reddit_embed_extracts_image_video_gif_and_gallery() {
    let img_html = r#"
        <div data-faceplate-tracking-context="{&quot;post&quot;:{&quot;id&quot;:&quot;t3_1ytw55p&quot;,&quot;url&quot;:&quot;https://i.redd.it/zzamkc33bv9i1.png&quot;,&quot;type&quot;:&quot;image&quot;},&quot;subreddit&quot;:{&quot;name&quot;:&quot;btechtards&quot;}}"></div>
    "#;
    let img = parse_reddit_embed_html(
        img_html,
        "https://www.reddit.com/r/Btechtards/comments/1ytw55p/stats/",
    )
    .unwrap();
    assert_eq!(img.items.len(), 1);
    assert_eq!(img.items[0].kind, "photo");
    assert_eq!(img.items[0].url, "https://i.redd.it/zzamkc33bv9i1.png");
    assert_eq!(img.author.as_deref(), Some("r/btechtards"));

    let vid_html = r#"
        <div id="canonical-url-updater" value="https://www.reddit.com/r/TwentiesIndia/comments/1ywgnt8/cancel_kusha_kapila/"></div>
        <img alt="media poster" src="https://external.invalid/poster.jpg" />
        <div data-faceplate-tracking-context="{&quot;post&quot;:{&quot;id&quot;:&quot;t3_1ywgnt8&quot;,&quot;url&quot;:&quot;https://v.redd.it/im061vgk8iai1&quot;,&quot;type&quot;:&quot;video&quot;},&quot;subreddit&quot;:{&quot;name&quot;:&quot;twentiesindia&quot;}}"></div>
        <source src="https://v.redd.it/im061vgk8iai1/HLSPlaylist.m3u8?f=sd&amp;v=1" />
    "#;
    let vid = parse_reddit_embed_html(
        vid_html,
        "https://www.reddit.com/r/TwentiesIndia/comments/1ywgnt8/cancel_kusha_kapila/",
    )
    .unwrap();
    assert_eq!(vid.items.len(), 1);
    assert_eq!(vid.items[0].kind, "video");
    assert_eq!(
        vid.items[0].url,
        "https://v.redd.it/im061vgk8iai1/HLSPlaylist.m3u8?f=sd&v=1"
    );
    assert_eq!(vid.title, "cancel kusha kapila");

    let gal_html = r#"
        <div data-faceplate-tracking-context="{&quot;post&quot;:{&quot;id&quot;:&quot;t3_1yvp8bk&quot;,&quot;url&quot;:&quot;https://www.reddit.com/gallery/1yvp8bk&quot;,&quot;type&quot;:&quot;gallery&quot;},&quot;subreddit&quot;:{&quot;name&quot;:&quot;odisha&quot;}}"></div>
        <gallery-carousel><ul>
          <li slot="page-1"><img alt="r/Odisha - Full moon" src="https://preview.redd.it/a.jpeg?width=640&amp;s=1" srcset="https://preview.redd.it/a.jpeg?width=320&amp;s=1 320w, https://preview.redd.it/a.jpeg?width=1080&amp;s=2 1080w" /></li>
          <li slot="page-2"><img alt="r/Odisha - Full moon" src="https://preview.redd.it/b.jpeg?width=640&amp;s=3" srcset="https://preview.redd.it/b.jpeg?width=1080&amp;s=4 1080w" /></li>
        </ul></gallery-carousel>
    "#;
    let gal = parse_reddit_embed_html(
        gal_html,
        "https://www.reddit.com/r/Odisha/comments/1yvp8bk/full_moon/",
    )
    .unwrap();
    assert_eq!(gal.items.len(), 2);
    assert_eq!(gal.title, "Full moon");
    assert_eq!(
        gal.items[0].url,
        "https://preview.redd.it/a.jpeg?width=1080&s=2"
    );
    assert_eq!(
        gal.items[1].url,
        "https://preview.redd.it/b.jpeg?width=1080&s=4"
    );

    let gif_html = r#"
        <div data-faceplate-tracking-context="{&quot;post&quot;:{&quot;id&quot;:&quot;t3_1abcgif&quot;,&quot;url&quot;:&quot;https://i.redd.it/anim123.gif&quot;,&quot;type&quot;:&quot;gif&quot;},&quot;subreddit&quot;:{&quot;name&quot;:&quot;gifs&quot;}}"></div>
    "#;
    let gif = parse_reddit_embed_html(
        gif_html,
        "https://www.reddit.com/r/gifs/comments/1abcgif/cool_gif/",
    )
    .unwrap();
    assert_eq!(gif.items[0].kind, "gif");
    assert_eq!(gif.items[0].filename, "reddit_1abcgif.gif");
}
